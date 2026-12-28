use anyhow::{Context, Result};
use keywave::{Computer, DiscoveryKey, Id, Layout, Preferences};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize, Clone)]
pub struct Profile {
    pub secret: [u8; 32],
    pub discovery_key: DiscoveryKey,
    pub preferences: Preferences,
    pub trusted: Vec<(Id, String)>,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub first_run: bool,
    #[serde(default)]
    pub last_connected: Vec<(Id, u64)>,
    #[serde(default)]
    pub peer_os: Vec<(Id, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismissed_update: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismissed_update_popup: Option<String>,
    /// When this computer started to use Keywave, in seconds since 1970.
    #[serde(default)]
    pub first_used: Option<u64>,
    /// Whether the invitation to sponsor Keywave was on screen.
    #[serde(default)]
    pub invited: bool,
    /// Where all computers are.
    #[serde(default)]
    pub layout: Layout,
}

impl Profile {
    pub fn offline_peers(&self) -> Vec<Computer> {
        self.trusted
            .iter()
            .map(|(id, name)| Computer {
                id: *id,
                name: name.clone(),
                os: self
                    .peer_os
                    .iter()
                    .find(|(key, _)| key == id)
                    .map(|(_, os)| os.clone()),
                trusted: true,
                online: false,
                ready: false,
            })
            .collect()
    }
}

struct SessionLock(File);

impl Drop for SessionLock {
    fn drop(&mut self) {
        // A child between fork and exec can still hold a duplicate descriptor.
        // End the lock with this session instead of waiting for the last close.
        let _ = self.0.unlock();
    }
}

pub struct Store {
    _lock: SessionLock,
    path: PathBuf,
    pub profile: Profile,
}

impl Store {
    #[cfg(test)]
    pub fn open(dir: &Path) -> Result<Self> {
        Self::open_with_recovery(dir, || Ok(false))?.context("Profile recovery declined")
    }

    /// Keep the session lock across confirmation, backup and replacement.
    /// Read errors and an occupied session must never offer a profile reset.
    pub fn open_with_recovery(
        dir: &Path,
        confirm: impl FnOnce() -> Result<bool>,
    ) -> Result<Option<Self>> {
        fs::create_dir_all(dir)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("session.lock"))?;
        lock.try_lock()
            .context("Keywave is already running or the profile is locked")?;
        let lock = SessionLock(lock);
        let path = dir.join("profile.json");
        let (profile, persist) = match fs::read(&path) {
            Ok(bytes) => {
                let original = Zeroizing::new(bytes);
                match read_profile(&original) {
                    Ok(profile) => profile,
                    Err(_) => {
                        if !confirm()? {
                            return Ok(None);
                        }
                        // A user may have repaired the file while the dialog was open.
                        anyhow::ensure!(
                            Zeroizing::new(fs::read(&path)?) == original,
                            "The profile changed. Reopen Keywave to load it."
                        );
                        let profile = fresh_profile()?;
                        backup(dir, &original).context("Could not back up the original profile")?;
                        (profile, true)
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (fresh_profile()?, true),
            Err(e) => return Err(e.into()),
        };
        if persist {
            write(&path, &profile)?;
        }
        Ok(Some(Self {
            _lock: lock,
            path,
            profile,
        }))
    }

    /// The folder of the profile, for other files of Keywave.
    pub fn dir(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("."))
    }

    pub fn commit(&mut self, profile: Profile) -> Result<()> {
        write(&self.path, &profile)?;
        self.profile = profile;
        Ok(())
    }
}

fn fresh_profile() -> Result<Profile> {
    let hostname = hostname::get()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .filter(|c| !c.is_control())
        .take(keywave::NAME_LIMIT)
        .collect::<String>();
    let name = if hostname.trim().is_empty() {
        "My computer"
    } else {
        hostname.trim()
    };
    let mut preferences = Preferences::new(name.into());
    preferences.set_language(relay_desktop::Language::system());
    preferences.validate().map_err(anyhow::Error::msg)?;
    Ok(Profile {
        secret: relay_links::generate_secret().map_err(anyhow::Error::msg)?,
        discovery_key: DiscoveryKey::open(),
        preferences,
        trusted: vec![],
        paused: false,
        first_run: true,
        last_connected: vec![],
        peer_os: vec![],
        dismissed_update: None,
        dismissed_update_popup: None,
        first_used: None,
        invited: false,
        layout: Layout::default(),
    })
}

fn backup(dir: &Path, original: &[u8]) -> Result<()> {
    let mut file = tempfile::Builder::new()
        .prefix("profile-backup-")
        .suffix(".json")
        .tempfile_in(dir)?;
    file.write_all(original)?;
    file.as_file().sync_all()?;
    file.keep()?;
    Ok(())
}

// Only a missing field identifies a legacy install. A malformed key must
// never be silently replaced, as that would strand all other computers.
fn read_profile(bytes: &[u8]) -> Result<(Profile, bool)> {
    let mut fields: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(bytes)?;
    let migrate = !fields.contains_key("discovery_key");
    if migrate {
        let key = DiscoveryKey::open();
        fields.insert("discovery_key".into(), serde_json::to_value(key)?);
    }
    let profile: Profile = serde_json::from_value(fields.into())?;
    profile.preferences.validate().map_err(anyhow::Error::msg)?;
    Ok((profile, migrate))
}

// Write the new identity and trust list together. NamedTempFile creates a
// private file (0600 on Unix) and persists it via same-directory replacement.
fn write(path: &Path, profile: &Profile) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    file.write_all(&Zeroizing::new(serde_json::to_vec_pretty(profile)?))?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn an_inherited_descriptor_does_not_keep_the_session_locked() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path())?;
        // Model a child between fork and exec without relying on timing.
        let inherited = store._lock.0.try_clone()?;
        assert!(Store::open(dir.path()).is_err());
        drop(store);
        let next = Store::open(dir.path())?;
        drop(inherited);
        assert!(Store::open(dir.path()).is_err());
        drop(next);
        Ok(())
    }

    #[test]
    fn profile_survives_restart_and_excludes_another_process() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        let mut profile = store.profile.clone();
        assert!(profile.first_run);
        profile.first_run = false;
        profile.last_connected.push(([1; 32], 123));
        assert!(profile.discovery_key.is_open());
        assert!(profile.preferences.start_at_login);
        profile.preferences.start_at_login = false;
        profile.discovery_key = DiscoveryKey::generate().unwrap();
        let key = profile.discovery_key.clone();
        let id = profile.secret;
        profile.preferences.name = "Zenith".into();
        profile.trusted.push(([1; 32], "Orion".into()));
        store.commit(profile).unwrap();
        assert!(Store::open(dir.path()).is_err());
        drop(store);
        let restored = Store::open(dir.path()).unwrap();
        assert!(!restored.profile.first_run);
        assert_eq!(restored.profile.last_connected, vec![([1; 32], 123)]);
        assert_eq!(restored.profile.secret, id);
        assert_eq!(restored.profile.discovery_key, key);
        assert_eq!(restored.profile.trusted[0].0, [1; 32]);
        assert_eq!(restored.profile.preferences.name, "Zenith");
        assert!(!restored.profile.preferences.start_at_login);
    }

    #[test]
    fn upgrades_once_without_changing_identity_preferences_or_trust() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        let prefs = Preferences::new("Studio".into());
        let mut old = serde_json::json!({
            "secret": vec![42; 32],
            "preferences": prefs,
            "trusted": [([12; 32], "Orion")],
        });
        old["preferences"]
            .as_object_mut()
            .unwrap()
            .remove("start_at_login");
        fs::write(&path, old.to_string()).unwrap();
        let migrated = Store::open(dir.path()).unwrap().profile;
        assert!(!migrated.first_run);
        assert!(migrated.discovery_key.is_open());
        assert_eq!(migrated.secret, [42; 32]);
        assert_eq!(migrated.preferences, prefs);
        assert_eq!(migrated.trusted, [([12; 32], "Orion".to_string())]);
        let saved = Store::open(dir.path()).unwrap();
        assert_eq!(saved.profile.discovery_key, migrated.discovery_key);
    }

    #[test]
    fn malformed_key_does_not_reset_or_rewrite_the_profile() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        let mut fields = serde_json::to_value(Store::open(dir.path()).unwrap().profile).unwrap();
        for invalid in [serde_json::Value::Null, "invalid".into()] {
            fields["discovery_key"] = invalid;
            let bytes = fields.to_string();
            fs::write(&path, &bytes).unwrap();
            assert!(Store::open(dir.path()).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn corrupt_identity_is_not_silently_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        fs::write(&path, "bad").unwrap();
        assert!(Store::open(dir.path()).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "bad");
    }

    #[test]
    fn recovery_backs_up_each_invalid_profile_before_repairing_it() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("profile.json");
        let mut original = Store::open(dir.path())?.profile;
        original.preferences.name.clear();
        original.discovery_key = DiscoveryKey::generate().unwrap();
        original.trusted.push(([3; 32], "Studio".into()));
        let invalid = serde_json::to_vec(&original)?;
        for bytes in [&invalid[..], b"\xff\xfe\0"] {
            fs::write(&path, bytes)?;
            let restored = Store::open_with_recovery(dir.path(), || Ok(true))?.unwrap();
            assert_ne!(restored.profile.secret, original.secret);
            assert!(restored.profile.discovery_key.is_open());
            assert!(restored.profile.trusted.is_empty());
            assert!(restored.profile.first_run);
            let id = restored.profile.secret;
            drop(restored);
            assert_eq!(Store::open(dir.path())?.profile.secret, id);
        }
        let backups: Vec<_> = dir
            .path()
            .read_dir()?
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("profile-backup-")
            })
            .map(|entry| fs::read(entry.path()).unwrap())
            .collect();
        assert_eq!(backups.len(), 2);
        assert!(backups.contains(&invalid));
        assert!(backups.contains(&b"\xff\xfe\0".to_vec()));
        Ok(())
    }

    #[test]
    fn recovery_skips_locks_read_errors_and_concurrent_repairs() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("profile.json");
        let active = Store::open(dir.path())?;
        assert!(Store::open_with_recovery(dir.path(), || panic!("locked")).is_err());
        drop(active);
        fs::write(&path, "broken")?;
        assert!(Store::open_with_recovery(dir.path(), || Ok(false))?.is_none());
        assert_eq!(fs::read_to_string(&path)?, "broken");
        let changed = Store::open_with_recovery(dir.path(), || {
            fs::write(&path, "new contents")?;
            Ok(true)
        });
        assert!(changed.is_err());
        assert_eq!(fs::read_to_string(&path)?, "new contents");
        fs::remove_file(&path)?;
        fs::create_dir(&path)?;
        assert!(Store::open_with_recovery(dir.path(), || panic!("unreadable")).is_err());
        assert_eq!(dir.path().read_dir()?.count(), 2);
        Ok(())
    }
}
