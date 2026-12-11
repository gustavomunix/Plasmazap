// SPDX-License-Identifier: GPL-3.0-or-later
//! `Desktop` QML singleton: autostart toggle backed by `crate::desktop::desktop_bridge`.
//! The invokable is `requestAutostart` (not `setAutostart`) so it does not clash with the
//! generated `autostart` property setter. Verified against notes §A/§E.

use std::pin::Pin;

use cxx_qt::Threading;
use cxx_qt_lib::QString;

use crate::desktop::autostart::{self, AutostartError};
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
        #[qproperty(QString, launcher_name)]
        #[qproperty(QString, language)]
        type Desktop = super::DesktopRust;

        #[qinvokable]
        fn request_autostart(self: Pin<&mut Desktop>, enabled: bool);

        /// Applies a launcher display name (`Plasmazap` or `WhatsApp`,
        /// spec §7). The default deletes the user-level override.
        #[qinvokable]
        fn request_launcher_name(self: Pin<&mut Desktop>, name: QString);

        /// T58: apply a UI language via KLocalizedString (empty = system).
        #[qinvokable]
        fn request_language(self: Pin<&mut Desktop>, locale: QString);
    }

    impl cxx_qt::Threading for Desktop {}
}

pub struct DesktopRust {
    autostart: bool,
    error_text: QString,
    launcher_name: QString,
    language: QString,
}

impl Default for DesktopRust {
    fn default() -> Self {
        Self {
            autostart: crate::desktop::desktop_bridge::initial_autostart(),
            error_text: QString::default(),
            launcher_name: QString::from(
                &autostart::current_launcher_name(&autostart::data_home()),
            ),
            language: QString::default(),
        }
    }
}

impl qobject::Desktop {
    /// Synchronous small-file write on the Qt thread (no network, DB or
    /// codec work): the override is a few hundred bytes under
    /// `$XDG_DATA_HOME/applications/`. Errors surface via `error_text`,
    /// following the `AutostartError::Io` precedent below.
    fn request_language(mut self: Pin<&mut Self>, locale: QString) {
        let wanted = locale.to_string();
        const ALLOWED: [&str; 3] = ["", "en", "pt_BR"];
        if !ALLOWED.contains(&wanted.as_str()) {
            self.as_mut()
                .set_error_text(QString::from("unknown language"));
            return;
        }
        if !wanted.is_empty() {
            kde::kde_set_locale(&wanted);
        }
        self.as_mut().set_error_text(QString::default());
        self.as_mut().set_language(QString::from(&wanted));
    }

    fn request_launcher_name(mut self: Pin<&mut Self>, name: QString) {
        let wanted = name.to_string();
        if wanted != autostart::LAUNCHER_NAME_DEFAULT && wanted != autostart::LAUNCHER_NAME_SHORT {
            self.as_mut()
                .set_error_text(QString::from("unknown launcher name"));
            return;
        }
        match autostart::set_launcher_name(
            &autostart::data_home(),
            &autostart::system_data_dirs(),
            &wanted,
        ) {
            Ok(()) => {
                self.as_mut().set_error_text(QString::default());
                let current = autostart::current_launcher_name(&autostart::data_home());
                self.as_mut().set_launcher_name(QString::from(&current));
            }
            Err(e) => {
                self.as_mut().set_error_text(QString::from(&e.to_string()));
            }
        }
    }

    fn request_autostart(self: Pin<&mut Self>, enabled: bool) {
        let thread = self.qt_thread();
        // Qt thread: resolve every user-visible string here and in the `queue`
        // closure below. The worker future runs on the tokio pool and only
        // carries the pure `AutostartError` kind back.
        let reason =
            kde::kde_i18nc("@info", "Receive messages while the window is closed").to_string();
        crate::runtime().spawn(async move {
            let result = crate::desktop::desktop_bridge::apply_autostart(enabled, &reason).await;
            let _ = thread.queue(move |mut o| match result {
                Ok(v) => {
                    o.as_mut().set_error_text(QString::default());
                    o.as_mut().set_autostart(v);
                }
                Err(e) => {
                    let text = match &e {
                        AutostartError::Denied => {
                            kde::kde_i18nc("@info", "Autostart was not allowed")
                        }
                        AutostartError::Io(ioe) => QString::from(&ioe.to_string()),
                        AutostartError::Portal(detail) => QString::from(detail),
                    };
                    o.as_mut().set_error_text(text);
                }
            });
        });
    }
}
