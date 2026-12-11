// SPDX-License-Identifier: GPL-3.0-or-later
use std::ffi::{c_char, c_void};
use std::pin::Pin;

use cxx_qt_lib::QQmlApplicationEngine;

// C ABI instead of a bridge module: cxx-qt-build 0.8.1 rejects bridge files spread over several
// directories (QTBUG-93443), and src/kde_shim.rs already lives in src/. Linking per notes §C.
unsafe extern "C" {
    fn wap_install_tray_c(
        engine: *mut c_void,
        app_id: *const c_char,
        app_id_len: usize,
        title: *const c_char,
        title_len: usize,
    ) -> bool;
    fn wap_tray_set_unread_c(count: i32);
    fn wap_tray_set_connection_c(state: i32);
}

/// T59: tray connection state shown by the status-notifier item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayConnection {
    Connected,
    Offline,
    NeedsAttention,
}

impl TrayConnection {
    pub fn code(self) -> i32 {
        match self {
            Self::Connected => 0,
            Self::Offline => 1,
            Self::NeedsAttention => 2,
        }
    }
}

/// T59: map the controller state (+ attention flag) to the tray state.
/// Offline wins over attention: a disconnected client cannot demand
/// attention for new activity it cannot receive.
pub fn tray_connection_for(state: &str, needs_attention: bool) -> TrayConnection {
    if state == "ready" {
        if needs_attention {
            TrayConnection::NeedsAttention
        } else {
            TrayConnection::Connected
        }
    } else {
        TrayConnection::Offline
    }
}

/// T59: push the connection state to the tray item (no-op pre-install).
pub fn set_connection(state: TrayConnection) {
    // SAFETY: plain-int FFI, no pointers cross the boundary.
    unsafe {
        wap_tray_set_connection_c(state.code());
    }
}

/// Negative counts are meaningless on a badge: clamp to zero before the FFI
/// call so every caller shares one saturation rule.
pub fn saturate_unread(count: i64) -> i32 {
    i32::try_from(count).unwrap_or(i32::MAX).max(0)
}

/// Update the tray unread badge (P1-2). No-op before `install_tray` ran: the
/// C++ side holds no item and returns early.
pub fn set_unread(count: i64) {
    let count = saturate_unread(count);
    // SAFETY: plain-int FFI, no pointers cross the boundary.
    unsafe {
        wap_tray_set_unread_c(count);
    }
}

/// Installs the KStatusNotifierItem for the first root window; false (and no changes) when there is none.
pub fn install_tray(engine: Pin<&mut QQmlApplicationEngine>) -> bool {
    let title = crate::kde_shim::ffi::kde_i18nc("@title", "Plasmazap").to_string();
    let app_id = crate::APP_ID;
    // SAFETY: the engine is only borrowed for the call and never moved; strings outlive the call.
    unsafe {
        let engine = engine.get_unchecked_mut() as *mut QQmlApplicationEngine as *mut c_void;
        wap_install_tray_c(
            engine,
            app_id.as_ptr().cast(),
            app_id.len(),
            title.as_ptr().cast(),
            title.len(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[test]
    fn t59_tray_connection_mapping() {
        assert_eq!(
            tray_connection_for("ready", false),
            TrayConnection::Connected
        );
        assert_eq!(
            tray_connection_for("ready", true),
            TrayConnection::NeedsAttention
        );
        assert_eq!(
            tray_connection_for("offline", true),
            TrayConnection::Offline
        );
        assert_eq!(
            tray_connection_for("onboarding", false),
            TrayConnection::Offline
        );
        assert_eq!(
            tray_connection_for("logged_out", false),
            TrayConnection::Offline
        );
        set_connection(TrayConnection::Offline);
    }

    #[test]
    fn unread_badge_saturates() {
        assert_eq!(saturate_unread(0), 0);
        assert_eq!(saturate_unread(5), 5);
        assert_eq!(saturate_unread(-3), 0);
        assert_eq!(saturate_unread(i64::from(i32::MAX) + 1), i32::MAX);
    }

    /// Badge walk is a no-op before `install_tray`: the C++ side holds no
    /// item, so this pins no-crash headless behavior, not badge pixels.
    #[test]
    fn set_unread_is_noop_before_install() {
        set_unread(0);
        set_unread(5);
        set_unread(0);
    }
}
