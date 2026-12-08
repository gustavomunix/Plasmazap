// SPDX-License-Identifier: GPL-3.0-or-later
use std::io;
use std::path::{Path, PathBuf};

use crate::{APP_ID, BIN_NAME};

pub fn in_flatpak() -> bool {
    std::env::var_os("FLATPAK_ID").is_some() || Path::new("/.flatpak-info").exists()
}

/// Pure failure kinds from [`set_autostart`]. Carries data only — no translated strings:
/// resolving user-visible text needs the Qt thread (see `bridge::desktop`), while this
/// runs on the tokio worker. Verified against the cxx-qt 0.8 book threading notes (§E).
#[derive(Debug)]
pub enum AutostartError {
    /// Host `.desktop` file write/remove failed.
    Io(io::Error),
    /// The background-portal request itself failed.
    Portal(String),
    /// The portal answered but did not grant the requested state.
    Denied,
}

impl std::fmt::Display for AutostartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "autostart file: {e}"),
            Self::Portal(e) => write!(f, "autostart portal: {e}"),
            Self::Denied => write!(f, "autostart request denied"),
        }
    }
}

impl std::error::Error for AutostartError {}

pub fn autostart_desktop_entry() -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Plasmazap\n\
         Exec={BIN_NAME} --minimized\n\
         Icon={APP_ID}\n\
         X-KDE-autostart-phase=2\n\
         X-GNOME-Autostart-enabled=true\n\
         NoDisplay=true\n"
    )
}

pub fn autostart_path(config_home: &Path) -> PathBuf {
    config_home
        .join("autostart")
        .join(format!("{APP_ID}.desktop"))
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

/// Launcher display-name options (Settings > General, spec §7). The default
/// stays `Plasmazap`; choosing `WhatsApp` writes a user-level override.
pub const LAUNCHER_NAME_DEFAULT: &str = "Plasmazap";
pub const LAUNCHER_NAME_SHORT: &str = "WhatsApp";

/// User-level desktop-file override: same basename as the installed file, so
/// launchers prefer it. The installed file is never edited.
pub fn launcher_override_path(data_home: &Path) -> PathBuf {
    data_home
        .join("applications")
        .join(format!("{APP_ID}.desktop"))
}

/// `$XDG_DATA_HOME`, falling back to `~/.local/share`.
pub fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share")
        })
}

/// Directories searched for the installed launcher file, in order.
pub fn system_data_dirs() -> Vec<PathBuf> {
    std::env::var_os("XDG_DATA_DIRS")
        .filter(|v| !v.is_empty())
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_else(|| {
            vec![
                PathBuf::from("/usr/local/share"),
                PathBuf::from("/usr/share"),
            ]
        })
}

/// Embedded copy of `data/io.github.whatsapp_plasma.WhatsAppPlasma.desktop`:
/// fallback base for the override when no installed file is found.
pub fn installed_desktop_entry() -> String {
    format!(
        "[Desktop Entry]\n\
         Name={LAUNCHER_NAME_DEFAULT}\n\
         GenericName=Messaging Client\n\
         Comment=Unofficial WhatsApp client for Plasma\n\
         Exec={BIN_NAME}\n\
         Icon={APP_ID}\n\
         Type=Application\n\
         Terminal=false\n\
         Categories=Network;InstantMessaging;Chat;Qt;KDE;\n\
         StartupNotify=true\n\
         StartupWMClass=whatsapp-plasma\n"
    )
}

/// Base entry for the override: the installed launcher file when found in
/// `data_dirs`, else the embedded copy. The user's own applications dir is
/// never read here so a previous override cannot become its own base.
pub fn base_desktop_entry(data_dirs: &[PathBuf]) -> String {
    data_dirs
        .iter()
        .map(|d| d.join("applications").join(format!("{APP_ID}.desktop")))
        .find_map(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_else(installed_desktop_entry)
}

/// `base` with its `Name=` line replaced by `name` (inserted after the
/// section header when missing). Localised `Name[xx]=` lines are left alone,
/// and every other key is byte-identical.
pub fn launcher_override_entry(base: &str, name: &str) -> String {
    let mut out = String::new();
    let mut replaced = false;
    for line in base.lines() {
        if !replaced && line.starts_with("Name=") {
            out.push_str("Name=");
            out.push_str(name);
            replaced = true;
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    if !replaced {
        let header = "[Desktop Entry]\n";
        let insert = format!("Name={name}\n");
        if let Some(pos) = out.find(header) {
            out.insert_str(pos + header.len(), &insert);
        } else {
            out.insert_str(0, &insert);
        }
    }
    out
}

/// Applies `name`: the default deletes the override, anything else writes it
/// (creating the applications dir). Only the two spec §7 options are
/// accepted. Under the experimental Flatpak build `$XDG_DATA_HOME` is the
/// sandbox dir, so the override would need host access out of all gates.
pub fn set_launcher_name(data_home: &Path, data_dirs: &[PathBuf], name: &str) -> io::Result<()> {
    if name != LAUNCHER_NAME_DEFAULT && name != LAUNCHER_NAME_SHORT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("unknown launcher name: {name}"),
        ));
    }
    let path = launcher_override_path(data_home);
    if name == LAUNCHER_NAME_DEFAULT {
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    } else {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(
            &path,
            launcher_override_entry(&base_desktop_entry(data_dirs), name),
        )
    }
}

/// Reads the override's `Name=`; the default when absent or unreadable.
pub fn current_launcher_name(data_home: &Path) -> String {
    std::fs::read_to_string(launcher_override_path(data_home))
        .ok()
        .and_then(|text| {
            text.lines().find_map(|l| {
                l.strip_prefix("Name=")
                    .filter(|n| *n == LAUNCHER_NAME_SHORT || *n == LAUNCHER_NAME_DEFAULT)
                    .map(str::to_owned)
            })
        })
        .unwrap_or_else(|| LAUNCHER_NAME_DEFAULT.to_owned())
}

pub fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        })
}

/// Applies the autostart state. `reason` is shown by the portal prompt and must already
/// be translated: callers resolve it on the Qt thread before spawning this future.
pub async fn set_autostart(enabled: bool, reason: &str) -> Result<(), AutostartError> {
    if !in_flatpak() {
        return set_host_autostart(&config_home(), enabled).map_err(AutostartError::Io);
    }
    use ashpd::desktop::background::Background;
    let response = Background::request()
        .auto_start(enabled)
        .command([BIN_NAME, "--minimized"])
        .reason(reason)
        .send()
        .await
        .and_then(|r| r.response())
        .map_err(|e| AutostartError::Portal(e.to_string()))?;
    if response.auto_start() != enabled {
        return Err(AutostartError::Denied);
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
        assert_eq!(
            path,
            dir.path()
                .join("autostart/io.github.whatsapp_plasma.WhatsAppPlasma.desktop")
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[Desktop Entry]\nType=Application\nName=Plasmazap\nExec=whatsapp-plasma --minimized\n\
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
    fn launcher_override_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("data");
        let sys = dir.path().join("sys");
        // A fake installed file with a localised name and an extra key.
        std::fs::create_dir_all(sys.join("applications")).unwrap();
        let installed = "[Desktop Entry]\nName=WhatsApp-Plasma\nName[de]=WhatsApp-Plasma\n\
             GenericName=Messaging Client\nExec=whatsapp-plasma\nIcon=io.github.whatsapp_plasma.WhatsAppPlasma\n";
        std::fs::write(
            sys.join("applications")
                .join(format!("{}.desktop", crate::APP_ID)),
            installed,
        )
        .unwrap();
        let dirs = vec![sys.clone()];

        // No override yet: the default shows.
        assert_eq!(current_launcher_name(&home), LAUNCHER_NAME_DEFAULT);
        assert!(!launcher_override_path(&home).exists());

        // Unknown names are refused and write nothing.
        assert!(set_launcher_name(&home, &dirs, "Other").is_err());
        assert!(!launcher_override_path(&home).exists());

        // Choosing WhatsApp writes the override: Name=WhatsApp present,
        // every other key byte-identical to the installed file.
        set_launcher_name(&home, &dirs, LAUNCHER_NAME_SHORT).unwrap();
        let path = launcher_override_path(&home);
        assert_eq!(
            path,
            home.join("applications/io.github.whatsapp_plasma.WhatsAppPlasma.desktop")
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.lines().any(|l| l == "Name=WhatsApp"), "{text}");
        let stripped: Vec<_> = text.lines().filter(|l| !l.starts_with("Name=")).collect();
        let base_stripped: Vec<_> = installed
            .lines()
            .filter(|l| !l.starts_with("Name="))
            .collect();
        assert_eq!(stripped, base_stripped);
        // The localised name survives the single-line replacement.
        assert!(
            text.lines().any(|l| l == "Name[de]=WhatsApp-Plasma"),
            "{text}"
        );
        assert_eq!(current_launcher_name(&home), LAUNCHER_NAME_SHORT);

        // Switching back deletes the override.
        set_launcher_name(&home, &dirs, LAUNCHER_NAME_DEFAULT).unwrap();
        assert!(!path.exists());
        assert_eq!(current_launcher_name(&home), LAUNCHER_NAME_DEFAULT);
        // Deleting again is idempotent.
        set_launcher_name(&home, &dirs, LAUNCHER_NAME_DEFAULT).unwrap();
    }

    #[test]
    fn launcher_override_entry_replaces_single_name_line() {
        let base = "[Desktop Entry]\nName=Old\nName[fr]=Vieux\nExec=x\n";
        let out = launcher_override_entry(base, LAUNCHER_NAME_SHORT);
        assert_eq!(
            out,
            "[Desktop Entry]\nName=WhatsApp\nName[fr]=Vieux\nExec=x\n"
        );
        // Missing Name= is inserted after the section header, not appended.
        let out = launcher_override_entry("[Desktop Entry]\nExec=x\n", LAUNCHER_NAME_SHORT);
        assert_eq!(out, "[Desktop Entry]\nName=WhatsApp\nExec=x\n");
    }

    #[test]
    fn desktop_entry_validates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("{APP_ID}.desktop"));
        std::fs::write(&path, autostart_desktop_entry()).unwrap();
        match std::process::Command::new("desktop-file-validate")
            .arg(&path)
            .output()
        {
            Err(_) => eprintln!("note: desktop-file-validate not found; skipping"),
            Ok(out) => {
                let text = format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                assert!(out.status.success() && !text.contains("error"), "{text}");
            }
        }
    }
}
