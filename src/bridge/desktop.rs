// SPDX-License-Identifier: GPL-3.0-or-later
//! `Desktop` QML singleton: autostart toggle backed by `crate::desktop::desktop_bridge`.
//! The invokable is `requestAutostart` (not `setAutostart`) so it does not clash with the
//! generated `autostart` property setter. Verified against notes §A/§E.

use std::pin::Pin;

use cxx_qt::Threading;
use cxx_qt_lib::QString;

use crate::desktop::autostart::AutostartError;
use crate::kde_shim::ffi as kde;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(bool, autostart)]
        #[qproperty(QString, error_text)]
        type Desktop = super::DesktopRust;

        #[qinvokable]
        fn request_autostart(self: Pin<&mut Desktop>, enabled: bool);
    }

    impl cxx_qt::Threading for Desktop {}
}

pub struct DesktopRust {
    autostart: bool,
    error_text: QString,
}

impl Default for DesktopRust {
    fn default() -> Self {
        Self {
            autostart: crate::desktop::desktop_bridge::initial_autostart(),
            error_text: QString::default(),
        }
    }
}

impl qobject::Desktop {
    fn request_autostart(self: Pin<&mut Self>, enabled: bool) {
        let thread = self.qt_thread();
        // Qt thread: resolve every user-visible string here and in the `queue`
        // closure below. The worker future runs on the tokio pool and only
        // carries the pure `AutostartError` kind back.
        let reason = kde::kde_i18nc("@info", "Receive messages while the window is closed").to_string();
        crate::runtime().spawn(async move {
            let result = crate::desktop::desktop_bridge::apply_autostart(enabled, &reason).await;
            let _ = thread.queue(move |mut o| match result {
                Ok(v) => {
                    o.as_mut().set_error_text(QString::default());
                    o.as_mut().set_autostart(v);
                }
                Err(e) => {
                    let text = match &e {
                        AutostartError::Denied => kde::kde_i18nc("@info", "Autostart was not allowed"),
                        AutostartError::Io(ioe) => QString::from(&ioe.to_string()),
                        AutostartError::Portal(detail) => QString::from(detail),
                    };
                    o.as_mut().set_error_text(text);
                }
            });
        });
    }
}
