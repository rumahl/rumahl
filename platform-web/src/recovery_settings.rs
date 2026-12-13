//! Recovery environment settings (boot/repair behaviour), stored per device.
//!
//! Kept in a small JSON file in the state directory so the recovery surface can
//! read and change how rumahl OS reacts to errors.

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};

const MAX_BYTES: usize = 256 * 1024;
static WRITER: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct RecoverySettings {
    /// Automatically restart a crashed/unresponsive app runtime.
    pub auto_repair: bool,
    /// Boot into a safe mode that keeps third-party apps stopped.
    pub safe_mode: bool,
    /// Apps quarantined after repeated crashes. Never auto-restarted.
    pub disabled_apps: Vec<String>,
}

impl Default for RecoverySettings {
    fn default() -> Self {
        Self {
            auto_repair: true,
            safe_mode: false,
            disabled_apps: Vec::new(),
        }
    }
}

impl RecoverySettings {
    pub fn set_disabled(&mut self, app_id: String, disabled: bool) -> io::Result<()> {
        if !disabled {
            self.disabled_apps.retain(|entry| entry != &app_id);
        } else if !is_disabled(self, &app_id) {
            if self.disabled_apps.len() >= 64 {
                return Err(io::Error::other("quarantine full"));
            }
            self.disabled_apps.push(app_id);
        }
        Ok(())
    }
}

/// Whether an app is quarantined and must not be auto-restarted.
pub fn is_disabled(settings: &RecoverySettings, app_id: &str) -> bool {
    settings.disabled_apps.iter().any(|entry| entry == app_id)
}

fn path(state_dir: &Path) -> PathBuf {
    state_dir.join("recovery-settings.json")
}

pub fn load(state_dir: Option<&Path>) -> RecoverySettings {
    let Some(dir) = state_dir else {
        return RecoverySettings::default();
    };
    read(dir).unwrap_or_else(|_| RecoverySettings {
        safe_mode: true,
        auto_repair: false,
        disabled_apps: Vec::new(),
    })
}

fn read(dir: &Path) -> io::Result<RecoverySettings> {
    let path = path(dir);
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(RecoverySettings::default()),
        Ok(meta) if !meta.is_file() => return Err(io::ErrorKind::InvalidData.into()),
        Err(e) => return Err(e),
        _ => {}
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn write(dir: &Path, settings: &RecoverySettings) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(settings)?;
    if bytes.len() > MAX_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut pending = tempfile::NamedTempFile::new_in(dir)?;
    pending.write_all(&bytes)?;
    pending.as_file().sync_all()?;
    pending.persist(path(dir))?;
    File::open(dir)?.sync_all()
}

/// The host broker stops the gateway before writing. Serialize gateway edits
/// and always merge against the latest complete file, never a fallback.
pub async fn update(
    state_dir: Option<&Path>,
    change: impl FnOnce(&mut RecoverySettings) -> io::Result<()> + Send + 'static,
) -> bool {
    let Some(dir) = state_dir.map(Path::to_owned) else {
        return false;
    };
    matches!(
        tokio::task::spawn_blocking(move || -> io::Result<()> {
            let _guard = WRITER
                .lock()
                .map_err(|_| io::Error::other("recovery writer unavailable"))?;
            fs::create_dir_all(&dir)?;
            let mut settings = read(&dir)?;
            change(&mut settings)?;
            write(&dir, &settings)
        })
        .await,
        Ok(Ok(()))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_quarantine_never_releases_an_unrelated_app() {
        let mut settings = RecoverySettings::default();
        for id in 0..64 {
            settings.set_disabled(id.to_string(), true).unwrap();
        }
        settings.set_disabled("0".into(), true).unwrap();
        assert!(settings.set_disabled("other".into(), true).is_err());
        assert!(is_disabled(&settings, "0"));
        settings.set_disabled("0".into(), false).unwrap();
        settings.set_disabled("other".into(), true).unwrap();
        assert_eq!(settings.disabled_apps.len(), 64);
    }

    #[tokio::test]
    async fn damaged_or_oversized_settings_suspend_repair_and_survive_updates() {
        let dir = tempfile::tempdir().unwrap();
        let state = Some(dir.path());
        assert!(load(state).auto_repair);
        assert!(!load(state).safe_mode);
        for bytes in [b"{".to_vec(), vec![b' '; MAX_BYTES + 1]] {
            fs::write(path(dir.path()), &bytes).unwrap();
            assert!(load(state).safe_mode);
            assert!(!load(state).auto_repair);
            assert!(!update(state, |_| Ok(())).await);
            assert_eq!(fs::read(path(dir.path())).unwrap(), bytes);
        }
    }

    #[tokio::test]
    async fn concurrent_changes_replace_complete_files_and_failed_edits_keep_last_version() {
        let dir = tempfile::tempdir().unwrap();
        let state = Some(dir.path());
        assert!(update(state, |_| Ok(())).await);
        let mut old = File::open(path(dir.path())).unwrap();
        let (one, two) = tokio::join!(
            update(state, |s| {
                s.disabled_apps.push("notes".into());
                Ok(())
            }),
            update(state, |s| {
                s.auto_repair = false;
                Ok(())
            }),
        );
        assert!(one && two);
        let mut before = String::new();
        old.read_to_string(&mut before).unwrap();
        assert!(
            serde_json::from_str::<RecoverySettings>(&before)
                .unwrap()
                .auto_repair
        );
        assert!(
            !update(state, |s| {
                s.disabled_apps.push("x".repeat(MAX_BYTES));
                Ok(())
            })
            .await
        );
        let current = load(state);
        assert!(!current.auto_repair);
        assert_eq!(current.disabled_apps, ["notes"]);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
