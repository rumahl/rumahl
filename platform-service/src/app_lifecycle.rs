//! Per-installation app lifecycle overrides (`always-on` / `on-demand`).
//!
//! The signed manifest declares a default lifecycle. Users may override it
//! per installed app: always-on apps start at system boot and are restarted
//! after crashes, while on-demand apps only run when opened. The override is
//! stored in a small owner-only JSON file on the persistent state volume and
//! read by both the platform catalog and the runtime supervisor.

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rumahl_core::RuntimeLifecycle;
use serde_json::{Map, Value, json};

const APP_LIFECYCLE_FILE: &str = "app-lifecycle.json";
const APP_LIFECYCLE_VERSION: u64 = 1;
const MAX_APP_LIFECYCLE_BYTES: usize = 256 * 1024;
const MAX_APP_LIFECYCLE_ENTRIES: usize = 512;

pub fn app_lifecycle_path(state_dir: &Path) -> PathBuf {
    state_dir.join(APP_LIFECYCLE_FILE)
}

fn valid_installation_key(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .chars()
            .all(|character| character.is_ascii_hexdigit() || character == '-')
}

fn read_map(path: &Path) -> BTreeMap<String, RuntimeLifecycle> {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return BTreeMap::new();
    };
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.len() > MAX_APP_LIFECYCLE_BYTES as u64
    {
        return BTreeMap::new();
    }
    let Ok(bytes) = std::fs::read(path) else {
        return BTreeMap::new();
    };
    let Ok(document) = serde_json::from_slice::<Value>(&bytes) else {
        return BTreeMap::new();
    };
    if document.get("lifecycleVersion").and_then(Value::as_u64) != Some(APP_LIFECYCLE_VERSION) {
        return BTreeMap::new();
    }
    let Some(apps) = document.get("apps").and_then(Value::as_object) else {
        return BTreeMap::new();
    };
    let mut map = BTreeMap::new();
    for (installation, value) in apps {
        if map.len() >= MAX_APP_LIFECYCLE_ENTRIES {
            break;
        }
        if !valid_installation_key(installation) {
            continue;
        }
        let Some(value) = value.as_str().and_then(RuntimeLifecycle::parse) else {
            continue;
        };
        map.insert(installation.clone(), value);
    }
    map
}

fn write_map(path: &Path, map: &BTreeMap<String, RuntimeLifecycle>) -> std::io::Result<()> {
    let Some(parent) = path.parent() else {
        return Err(std::io::Error::other(
            "app lifecycle store has no parent directory",
        ));
    };
    std::fs::create_dir_all(parent)?;
    let mut apps = Map::new();
    for (installation, lifecycle) in map.iter().take(MAX_APP_LIFECYCLE_ENTRIES) {
        apps.insert(
            installation.clone(),
            Value::String(lifecycle.as_str().to_owned()),
        );
    }
    let body = serde_json::to_vec(&json!({
        "lifecycleVersion": APP_LIFECYCLE_VERSION,
        "apps": Value::Object(apps),
    }))
    .map_err(|_| std::io::Error::other("app lifecycle store could not be encoded"))?;
    let temporary = parent.join(format!(".app-lifecycle.{}.tmp", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(&body)?;
        file.sync_all()?;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
        std::fs::rename(&temporary, path)?;
        if let Ok(directory) = std::fs::File::open(parent) {
            let _ = directory.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// Saved override, if the user changed the manifest default.
pub fn load(state_dir: &Path, installation: &str) -> Option<RuntimeLifecycle> {
    if !valid_installation_key(installation) {
        return None;
    }
    read_map(&app_lifecycle_path(state_dir))
        .remove(installation)
}

/// Effective lifecycle for one installation: user override, else manifest.
pub fn resolve(
    manifest_default: RuntimeLifecycle,
    state_dir: &Path,
    installation: &str,
) -> RuntimeLifecycle {
    load(state_dir, installation).unwrap_or(manifest_default)
}

/// Persists one installation's chosen lifecycle. Choosing the manifest default
/// removes the override so package updates can carry their default forward.
pub fn save(
    state_dir: &Path,
    installation: &str,
    manifest_default: RuntimeLifecycle,
    lifecycle: RuntimeLifecycle,
) -> Result<(), &'static str> {
    if !valid_installation_key(installation) {
        return Err("invalid installation id");
    }
    let path = app_lifecycle_path(state_dir);
    let mut map = read_map(&path);
    if lifecycle == manifest_default {
        map.remove(installation);
    } else {
        if !map.contains_key(installation) && map.len() >= MAX_APP_LIFECYCLE_ENTRIES {
            return Err("app lifecycle store is full");
        }
        map.insert(installation.to_owned(), lifecycle);
    }
    write_map(&path, &map).map_err(|_| "app lifecycle store could not be written")
}

/// Removes one installation's override on uninstall. Best effort.
pub fn clear_installation(state_dir: &Path, installation: &str) {
    if !valid_installation_key(installation) {
        return;
    }
    let path = app_lifecycle_path(state_dir);
    let mut map = read_map(&path);
    if map.remove(installation).is_some() {
        let _ = write_map(&path, &map);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "rumahl-lifecycle-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn override_round_trips_and_resolves_manifest_default() {
        let root = temp_root("roundtrip");
        let installation = "01990000-0000-7000-8000-000000000001";
        assert_eq!(
            resolve(RuntimeLifecycle::OnDemand, &root, installation),
            RuntimeLifecycle::OnDemand
        );
        save(
            &root,
            installation,
            RuntimeLifecycle::OnDemand,
            RuntimeLifecycle::AlwaysOn,
        )
        .unwrap();
        assert_eq!(
            resolve(RuntimeLifecycle::OnDemand, &root, installation),
            RuntimeLifecycle::AlwaysOn
        );
        let metadata = std::fs::metadata(app_lifecycle_path(&root)).unwrap();
        assert_eq!(metadata.permissions().mode() & 0o077, 0);
        // Choosing the manifest default removes the override.
        save(
            &root,
            installation,
            RuntimeLifecycle::OnDemand,
            RuntimeLifecycle::OnDemand,
        )
        .unwrap();
        assert_eq!(load(&root, installation), None);
        clear_installation(&root, installation);
        std::fs::remove_dir_all(root).unwrap();
    }
}
