// SPDX-License-Identifier: GPL-3.0-or-later
//! Backing state of the QML singleton `Desktop` (properties `autostart`, `errorText`; invokable
//! `setAutostart`). The cxx-qt QObject declaration cannot live in src/desktop/ while other bridge files
//! live elsewhere (cxx-qt-build 0.8.1, QTBUG-93443); see the L0f report's integration request.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::autostart::{self, AutostartError};
use crate::backend::accounts::data_root;

#[derive(Default)]
pub struct DesktopRust {
    pub autostart: bool,
    pub error_text: String,
}

#[derive(Serialize, Deserialize)]
struct DesktopFile {
    autostart: bool,
}

pub fn desktop_json_path(data_root: &Path) -> PathBuf {
    data_root.join("desktop.json")
}

pub fn load_flatpak_autostart(data_root: &Path) -> bool {
    std::fs::read(desktop_json_path(data_root))
        .ok()
        .and_then(|b| serde_json::from_slice::<DesktopFile>(&b).ok())
        .is_some_and(|f| f.autostart)
}

pub fn save_flatpak_autostart(data_root: &Path, enabled: bool) -> std::io::Result<()> {
    std::fs::create_dir_all(data_root)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(data_root, std::fs::Permissions::from_mode(0o700))?;
    }
    let json =
        serde_json::to_vec(&DesktopFile { autostart: enabled }).map_err(std::io::Error::other)?;
    std::fs::write(desktop_json_path(data_root), json)
}

/// Initial `autostart` value: host → the autostart file; Flatpak → the last accepted value.
pub fn initial_autostart() -> bool {
    if autostart::in_flatpak() {
        load_flatpak_autostart(&data_root())
    } else {
        autostart::host_autostart_enabled(&autostart::config_home())
    }
}

/// Runs on `runtime()`: applies the change and, under Flatpak, records the accepted value.
/// Returns the pure [`AutostartError`] kind; user-visible text is resolved on the Qt
/// thread by the caller (see `bridge::desktop`).
pub async fn apply_autostart(enabled: bool, reason: &str) -> Result<bool, AutostartError> {
    autostart::set_autostart(enabled, reason).await?;
    if autostart::in_flatpak() {
        save_flatpak_autostart(&data_root(), enabled).map_err(AutostartError::Io)?;
    }
    Ok(enabled)
}

impl DesktopRust {
    pub fn new() -> Self {
        Self {
            autostart: initial_autostart(),
            error_text: String::new(),
        }
    }

    /// Result queued back to the Qt thread: on error the old value stays and `error_text` is set.
    pub fn apply_result(&mut self, result: Result<bool, AutostartError>) {
        match result {
            Ok(v) => {
                self.autostart = v;
                self.error_text.clear();
            }
            Err(e) => self.error_text = e.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flatpak_autostart_persists() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        assert!(!load_flatpak_autostart(&root));
        save_flatpak_autostart(&root, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(desktop_json_path(&root)).unwrap(),
            r#"{"autostart":true}"#
        );
        assert!(load_flatpak_autostart(&root));
        save_flatpak_autostart(&root, false).unwrap();
        assert!(!load_flatpak_autostart(&root));
        std::fs::write(desktop_json_path(&root), "garbage").unwrap();
        assert!(!load_flatpak_autostart(&root));
    }

    #[test]
    fn error_keeps_old_value() {
        let mut d = DesktopRust {
            autostart: true,
            error_text: String::new(),
        };
        d.apply_result(Err(AutostartError::Denied));
        assert!(d.autostart);
        assert_eq!(d.error_text, "autostart request denied");
        d.apply_result(Ok(false));
        assert!(!d.autostart);
        assert!(d.error_text.is_empty());
    }
}
