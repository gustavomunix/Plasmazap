// SPDX-License-Identifier: GPL-3.0-or-later
use std::io;
use std::path::{Path, PathBuf};

use crate::{APP_ID, BIN_NAME};

pub fn in_flatpak() -> bool {
    std::env::var_os("FLATPAK_ID").is_some()
}

pub fn autostart_desktop_entry() -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=WhatsApp-Plasma\n\
         Exec={BIN_NAME} --minimized\n\
         Icon={APP_ID}\n\
         X-KDE-autostart-phase=2\n\
         X-GNOME-Autostart-enabled=true\n\
         NoDisplay=true\n"
    )
}

pub fn autostart_path(config_home: &Path) -> PathBuf {
    config_home.join("autostart").join(format!("{APP_ID}.desktop"))
}

pub fn set_host_autostart(config_home: &Path, enabled: bool) -> io::Result<()> {
    let path = autostart_path(config_home);
    if enabled {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, autostart_desktop_entry())
    } else {
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

pub fn host_autostart_enabled(config_home: &Path) -> bool {
    autostart_path(config_home).is_file()
}

pub fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"))
}

pub async fn set_autostart(enabled: bool) -> Result<(), String> {
    if !in_flatpak() {
        return set_host_autostart(&config_home(), enabled).map_err(|e| e.to_string());
    }
    use ashpd::desktop::background::Background;
    let reason = crate::kde_shim::ffi::kde_i18nc("@info", "Receive messages while the window is closed").to_string();
    let response = Background::request()
        .auto_start(enabled)
        .command([BIN_NAME, "--minimized"])
        .reason(reason.as_str())
        .send()
        .await
        .and_then(|r| r.response())
        .map_err(|e| e.to_string())?;
    if response.auto_start() != enabled {
        return Err(crate::kde_shim::ffi::kde_i18nc("@info", "Autostart was not allowed").to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_autostart_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!host_autostart_enabled(dir.path()));
        set_host_autostart(dir.path(), true).unwrap();
        let path = autostart_path(dir.path());
        assert_eq!(path, dir.path().join("autostart/io.github.whatsapp_plasma.WhatsAppPlasma.desktop"));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[Desktop Entry]\nType=Application\nName=WhatsApp-Plasma\nExec=whatsapp-plasma --minimized\n\
             Icon=io.github.whatsapp_plasma.WhatsAppPlasma\nX-KDE-autostart-phase=2\n\
             X-GNOME-Autostart-enabled=true\nNoDisplay=true\n"
        );
        assert!(host_autostart_enabled(dir.path()));
        set_host_autostart(dir.path(), false).unwrap();
        assert!(!path.exists());
        assert!(!host_autostart_enabled(dir.path()));
        set_host_autostart(dir.path(), false).unwrap();
    }

    #[test]
    fn desktop_entry_validates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("{APP_ID}.desktop"));
        std::fs::write(&path, autostart_desktop_entry()).unwrap();
        match std::process::Command::new("desktop-file-validate").arg(&path).output() {
            Err(_) => eprintln!("note: desktop-file-validate not found; skipping"),
            Ok(out) => {
                let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
                assert!(out.status.success() && !text.contains("error"), "{text}");
            }
        }
    }
}
