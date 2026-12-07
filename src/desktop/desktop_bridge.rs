// SPDX-License-Identifier: GPL-3.0-or-later
//! Backing state of the QML singleton `Desktop` (properties `autostart`, `errorText`; invokable
//! `setAutostart`). The cxx-qt QObject declaration cannot live in src/desktop/ while other bridge files
//! live elsewhere (cxx-qt-build 0.8.1, QTBUG-93443); see the L0f report's integration request.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::autostart;
use crate::APP_ID;

#[derive(Default)]
pub struct DesktopRust {
    pub autostart: bool,
    pub error_text: String,
}

#[derive(Serialize, Deserialize)]
struct DesktopFile {
    autostart: bool,
}

/// `$XDG_DATA_HOME/whatsapp-plasma` on the host, `$XDG_DATA_HOME/<app id>` under Flatpak.
pub fn data_root() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share"));
    base.join(if autostart::in_flatpak() { APP_ID } else { crate::BIN_NAME })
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
    let json = serde_json::to_vec(&DesktopFile { autostart: enabled }).map_err(std::io::Error::other)?;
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
pub async fn apply_autostart(enabled: bool) -> Result<bool, String> {
    autostart::set_autostart(enabled).await?;
    if autostart::in_flatpak() {
        save_flatpak_autostart(&data_root(), enabled).map_err(|e| e.to_string())?;
    }
    Ok(enabled)
}

impl DesktopRust {
    pub fn new() -> Self {
        Self { autostart: initial_autostart(), error_text: String::new() }
    }

    /// Result queued back to the Qt thread: on error the old value stays and `error_text` is set.
    pub fn apply_result(&mut self, result: Result<bool, String>) {
        match result {
            Ok(v) => {
                self.autostart = v;
                self.error_text.clear();
            }
            Err(e) => self.error_text = e,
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
        assert_eq!(std::fs::read_to_string(desktop_json_path(&root)).unwrap(), r#"{"autostart":true}"#);
        assert!(load_flatpak_autostart(&root));
        save_flatpak_autostart(&root, false).unwrap();
        assert!(!load_flatpak_autostart(&root));
        std::fs::write(desktop_json_path(&root), "garbage").unwrap();
        assert!(!load_flatpak_autostart(&root));
    }

    #[test]
    fn error_keeps_old_value() {
        let mut d = DesktopRust { autostart: true, error_text: String::new() };
        d.apply_result(Err("denied".into()));
        assert!(d.autostart);
        assert_eq!(d.error_text, "denied");
        d.apply_result(Ok(false));
        assert!(!d.autostart);
        assert!(d.error_text.is_empty());
    }
}
