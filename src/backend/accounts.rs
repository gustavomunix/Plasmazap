// SPDX-License-Identifier: GPL-3.0-or-later
//! Data root, per-account paths, the `accounts.json` registry and the single-instance lock.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{APP_ID, BIN_NAME};

const REGISTRY: &str = "accounts.json";

/// `$XDG_DATA_HOME/whatsapp-plasma` on the host, `$XDG_DATA_HOME/<app id>` only under
/// Flatpak (detected via `/.flatpak-info` or `FLATPAK_ID`). The single data root for the
/// whole app; every other module delegates here.
pub fn data_root() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default();
            home.join(".local/share")
        });
    base.join(if crate::desktop::autostart::in_flatpak() {
        APP_ID
    } else {
        BIN_NAME
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct AccountPaths {
    pub dir: PathBuf,
    pub whatsapp_db: PathBuf,
    pub app_db: PathBuf,
    pub media: PathBuf,
}

pub fn account_paths(root: &Path, id: &str) -> AccountPaths {
    let dir = root.join("accounts").join(id);
    AccountPaths {
        whatsapp_db: dir.join("whatsapp.db"),
        app_db: dir.join("app.db"),
        media: dir.join("media"),
        dir,
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct AccountEntry {
    pub id: String,
    pub pn: Option<String>,
    pub paired: bool,
    pub created_unix: u64,
    /// Server logout copy retained across restarts (W3/T15, D3): `Some`
    /// marks the entry unpaired-but-retained after a server `LoggedOut`
    /// (history and key survive; only the explicit voluntary logout
    /// wipes). Absent in registries written before W3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logout_message: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Registry {
    pub version: u32,
    pub active: Option<String>,
    pub accounts: Vec<AccountEntry>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            version: 1,
            active: None,
            accounts: Vec::new(),
        }
    }
}

fn private_dir(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

pub fn load_registry(root: &Path) -> io::Result<Registry> {
    let path = root.join(REGISTRY);
    let data = match fs::read(&path) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Registry::default()),
        Err(e) => return Err(e),
    };
    match serde_json::from_slice(&data) {
        Ok(reg) => Ok(reg),
        Err(e) => {
            let bak = root.join("accounts.json.bak");
            log::warn!(
                "registry {} unparsable ({e}); moved to {}",
                path.display(),
                bak.display()
            );
            fs::rename(&path, &bak)?;
            Ok(Registry::default())
        }
    }
}

pub fn save_registry(root: &Path, reg: &Registry) -> io::Result<()> {
    private_dir(root)?;
    let tmp = root.join("accounts.json.tmp");
    let json = serde_json::to_vec_pretty(reg).map_err(io::Error::other)?;
    {
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        f.write_all(&json)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, root.join(REGISTRY))
}

pub fn new_account_id() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("OS random source");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn create_account_dir(root: &Path, id: &str) -> io::Result<AccountPaths> {
    let p = account_paths(root, id);
    private_dir(root)?;
    private_dir(&root.join("accounts"))?;
    private_dir(&p.dir)?;
    private_dir(&p.media)?;
    Ok(p)
}

pub fn remove_account(root: &Path, reg: &mut Registry, id: &str) -> io::Result<()> {
    let dir = account_paths(root, id).dir;
    match fs::remove_dir_all(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    reg.accounts.retain(|a| a.id != id);
    if reg.active.as_deref() == Some(id) {
        reg.active = None;
    }
    save_registry(root, reg)
}

pub struct InstanceLock(#[allow(dead_code)] File);

pub fn acquire_instance_lock(root: &Path) -> io::Result<Option<InstanceLock>> {
    private_dir(root)?;
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("instance.lock"))?;
    // SAFETY: valid open fd owned by `f`.
    let rc = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        return Ok(Some(InstanceLock(f)));
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
        Ok(None)
    } else {
        Err(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard, OnceLock};

    /// Process env is global: serialize every test that mutates it.
    fn env_lock() -> &'static Mutex<()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
    }

    struct EnvGuard {
        xdg: Option<std::ffi::OsString>,
        flatpak_id: Option<std::ffi::OsString>,
    }

    impl EnvGuard {
        /// Sets `XDG_DATA_HOME` to `dir` and `FLATPAK_ID` to `flatpak_id`
        /// (or removes it), remembering the previous values for restore.
        fn hold(dir: &Path, flatpak_id: Option<&str>) -> (MutexGuard<'static, ()>, Self) {
            let guard = env_lock().lock().unwrap();
            let saved = Self {
                xdg: std::env::var_os("XDG_DATA_HOME"),
                flatpak_id: std::env::var_os("FLATPAK_ID"),
            };
            unsafe {
                std::env::set_var("XDG_DATA_HOME", dir);
                match flatpak_id {
                    Some(id) => std::env::set_var("FLATPAK_ID", id),
                    None => std::env::remove_var("FLATPAK_ID"),
                }
            }
            (guard, saved)
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            // SAFETY: still holding the mutex, so no other test observes this.
            unsafe {
                match &self.xdg {
                    Some(v) => std::env::set_var("XDG_DATA_HOME", v),
                    None => std::env::remove_var("XDG_DATA_HOME"),
                }
                match &self.flatpak_id {
                    Some(v) => std::env::set_var("FLATPAK_ID", v),
                    None => std::env::remove_var("FLATPAK_ID"),
                }
            }
        }
    }

    #[test]
    fn data_root_on_host_uses_bin_name() {
        let d = tempfile::tempdir().unwrap();
        // Declared `_env` first: tuple fields drop in declaration order, so the
        // env is restored while the mutex is still held.
        let (_env, _lock) = EnvGuard::hold(d.path(), None);
        if Path::new("/.flatpak-info").exists() {
            eprintln!("note: /.flatpak-info present; host branch not observable here");
            return;
        }
        assert_eq!(data_root(), d.path().join(BIN_NAME));
    }

    #[test]
    fn data_root_under_flatpak_uses_app_id() {
        let d = tempfile::tempdir().unwrap();
        // See above: `_env` first so restore runs before the mutex is released.
        let (_env, _lock) = EnvGuard::hold(d.path(), Some("org.example.App"));
        assert_eq!(data_root(), d.path().join(APP_ID));
    }

    fn entry(id: &str) -> AccountEntry {
        AccountEntry {
            id: id.into(),
            pn: None,
            paired: false,
            created_unix: 1,
            logout_message: None,
        }
    }

    #[test]
    fn registry_roundtrip() {
        let d = tempfile::tempdir().unwrap();
        let reg = Registry {
            version: 1,
            active: Some("a".into()),
            accounts: vec![entry("a")],
        };
        save_registry(d.path(), &reg).unwrap();
        assert_eq!(load_registry(d.path()).unwrap(), reg);
        assert!(!d.path().join("accounts.json.tmp").exists());
    }

    #[test]
    fn missing_registry_is_empty() {
        let d = tempfile::tempdir().unwrap();
        let reg = load_registry(d.path()).unwrap();
        assert_eq!(reg, Registry::default());
        assert_eq!(reg.version, 1);
    }

    #[test]
    fn corrupt_registry_is_backed_up() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("accounts.json"), "{nope").unwrap();
        assert_eq!(load_registry(d.path()).unwrap(), Registry::default());
        assert_eq!(
            fs::read_to_string(d.path().join("accounts.json.bak")).unwrap(),
            "{nope"
        );
    }

    #[test]
    fn account_paths_layout() {
        let p = account_paths(Path::new("/r"), "abc");
        assert_eq!(p.dir, Path::new("/r/accounts/abc"));
        assert_eq!(p.whatsapp_db, Path::new("/r/accounts/abc/whatsapp.db"));
        assert_eq!(p.app_db, Path::new("/r/accounts/abc/app.db"));
        assert_eq!(p.media, Path::new("/r/accounts/abc/media"));
    }

    #[test]
    fn account_dir_is_private() {
        let d = tempfile::tempdir().unwrap();
        let p = create_account_dir(d.path(), "x").unwrap();
        for dir in [&p.dir, &p.media] {
            assert_eq!(
                fs::metadata(dir).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
    }

    #[test]
    fn remove_account_leaves_others() {
        let d = tempfile::tempdir().unwrap();
        let a = create_account_dir(d.path(), "a").unwrap();
        let b = create_account_dir(d.path(), "b").unwrap();
        let mut reg = Registry {
            version: 1,
            active: Some("a".into()),
            accounts: vec![entry("a"), entry("b")],
        };
        remove_account(d.path(), &mut reg, "a").unwrap();
        assert!(!a.dir.exists());
        assert!(b.dir.exists());
        assert_eq!(reg.active, None);
        let loaded = load_registry(d.path()).unwrap();
        assert_eq!(loaded.accounts, vec![entry("b")]);
    }

    #[test]
    fn new_account_id_is_32_hex() {
        let id = new_account_id();
        assert_eq!(id.len(), 32);
        assert!(id.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
        assert_ne!(id, new_account_id());
    }

    #[test]
    fn instance_lock_is_exclusive() {
        let d = tempfile::tempdir().unwrap();
        let first = acquire_instance_lock(d.path()).unwrap();
        assert!(first.is_some());
        assert!(acquire_instance_lock(d.path()).unwrap().is_none());
        drop(first);
        assert!(acquire_instance_lock(d.path()).unwrap().is_some());
    }
}
