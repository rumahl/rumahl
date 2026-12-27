//! Persistent per-app environment overrides.
//!
//! Container apps receive their signed manifest environment from the package.
//! This store adds user-configured environment variables for one installation
//! (for example `TS_AUTHKEY` or `TS_ROUTES` for a background VPN app). It is
//! intentionally a small owner-only JSON file on the persistent state volume,
//! mirroring the per-app memory limit store: the platform service writes it
//! and the runtime supervisor reads it before every container prepare/start.
//!
//! Values are bounded and validated with the same constraints as container
//! service environment entries. The file is created with mode `0600` inside
//! the private state directory.

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rumahl_core::{
    AppManifest, AppSettingDeclaration, AppSettingDefault, AppSettingKind, InstallationId,
};
use rumahl_persistence_sqlite::{SqliteAppSettings, StoredAppSetting};
use serde_json::{Map, Value, json};

pub const MAX_APP_ENVIRONMENT_ENTRIES: usize = 64;
pub const MAX_APP_ENVIRONMENT_NAME_BYTES: usize = 128;
pub const MAX_APP_ENVIRONMENT_VALUE_BYTES: usize = 4096;
/// Caps one installation's serialized overrides so they always fit the
/// supervisor control protocol's single field bound.
pub const MAX_APP_ENVIRONMENT_TOTAL_BYTES: usize = 12 * 1024;
const APP_ENVIRONMENT_FILE: &str = "app-environment.json";
const APP_ENVIRONMENT_VERSION: u64 = 1;
const MAX_APP_ENVIRONMENT_FILE_BYTES: usize = 512 * 1024;
const MAX_APP_ENVIRONMENT_INSTALLATIONS: usize = 512;

pub fn app_environment_path(state_dir: &Path) -> PathBuf {
    state_dir.join(APP_ENVIRONMENT_FILE)
}

/// Validates one environment variable name using the container rule.
pub fn valid_name(name: &str) -> bool {
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    name.len() <= MAX_APP_ENVIRONMENT_NAME_BYTES
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// Validates one value. Newlines, carriage returns and NULs are rejected so a
/// value can never alter the line-oriented `NAME=VALUE` transport.
pub fn valid_value(value: &str) -> bool {
    value.len() <= MAX_APP_ENVIRONMENT_VALUE_BYTES
        && !value.contains('\0')
        && !value.contains('\n')
        && !value.contains('\r')
}

/// Validates and normalizes entries: names are unique and sorted so the
/// resulting container specification and its fingerprint stay deterministic.
pub fn normalize(
    entries: impl IntoIterator<Item = (String, String)>,
) -> Result<Vec<(String, String)>, &'static str> {
    let mut by_name = BTreeMap::new();
    let mut total = 0_usize;
    for (name, value) in entries {
        if !valid_name(&name) {
            return Err("invalid environment variable name");
        }
        if !valid_value(&value) {
            return Err("invalid environment variable value");
        }
        if by_name.contains_key(&name) {
            return Err("duplicate environment variable name");
        }
        if by_name.len() >= MAX_APP_ENVIRONMENT_ENTRIES {
            return Err("too many environment variables");
        }
        total = total
            .saturating_add(name.len())
            .saturating_add(value.len())
            .saturating_add(8);
        if total > MAX_APP_ENVIRONMENT_TOTAL_BYTES {
            return Err("environment variables are too large");
        }
        by_name.insert(name, value);
    }
    Ok(by_name.into_iter().collect())
}

fn valid_installation_key(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .chars()
            .all(|character| character.is_ascii_hexdigit() || character == '-')
}

type EnvironmentMap = BTreeMap<String, BTreeMap<String, String>>;

fn read_map(path: &Path) -> EnvironmentMap {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return EnvironmentMap::new();
    };
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.len() > MAX_APP_ENVIRONMENT_FILE_BYTES as u64
    {
        return EnvironmentMap::new();
    }
    let Ok(bytes) = std::fs::read(path) else {
        return EnvironmentMap::new();
    };
    let Ok(document) = serde_json::from_slice::<Value>(&bytes) else {
        return EnvironmentMap::new();
    };
    if document.get("environmentVersion").and_then(Value::as_u64) != Some(APP_ENVIRONMENT_VERSION) {
        return EnvironmentMap::new();
    }
    let Some(apps) = document.get("apps").and_then(Value::as_object) else {
        return EnvironmentMap::new();
    };
    let mut map = EnvironmentMap::new();
    for (installation, value) in apps {
        if map.len() >= MAX_APP_ENVIRONMENT_INSTALLATIONS {
            break;
        }
        if !valid_installation_key(installation) {
            continue;
        }
        let Some(entries) = value.as_object() else {
            continue;
        };
        let mut variables = BTreeMap::new();
        for (name, value) in entries {
            let Some(value) = value.as_str() else {
                continue;
            };
            if valid_name(name)
                && valid_value(value)
                && variables.len() < MAX_APP_ENVIRONMENT_ENTRIES
            {
                variables.insert(name.clone(), value.to_owned());
            }
        }
        if !variables.is_empty() {
            map.insert(installation.clone(), variables);
        }
    }
    map
}

fn write_map(path: &Path, map: &EnvironmentMap) -> std::io::Result<()> {
    let Some(parent) = path.parent() else {
        return Err(std::io::Error::other(
            "app environment store has no parent directory",
        ));
    };
    std::fs::create_dir_all(parent)?;
    let mut apps = Map::new();
    for (installation, variables) in map.iter().take(MAX_APP_ENVIRONMENT_INSTALLATIONS) {
        let mut entries = Map::new();
        for (name, value) in variables {
            entries.insert(name.clone(), Value::String(value.clone()));
        }
        apps.insert(installation.clone(), Value::Object(entries));
    }
    let body = serde_json::to_vec(&json!({
        "environmentVersion": APP_ENVIRONMENT_VERSION,
        "apps": Value::Object(apps),
    }))
    .map_err(|_| std::io::Error::other("app environment store could not be encoded"))?;
    let temporary = parent.join(format!(".app-environment.{}.tmp", std::process::id()));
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

/// Reads the persisted overrides for one installation, sorted by name.
pub fn load(state_dir: &Path, installation: &str) -> Vec<(String, String)> {
    if !valid_installation_key(installation) {
        return Vec::new();
    }
    read_map(&app_environment_path(state_dir))
        .remove(installation)
        .map(|variables| variables.into_iter().collect())
        .unwrap_or_default()
}

/// Replaces the persisted overrides for one installation. An empty list
/// removes the installation's entry.
pub fn save(
    state_dir: &Path,
    installation: &str,
    entries: &[(String, String)],
) -> Result<(), &'static str> {
    if !valid_installation_key(installation) {
        return Err("invalid installation id");
    }
    let normalized = normalize(entries.iter().cloned())?;
    let path = app_environment_path(state_dir);
    let mut map = read_map(&path);
    if normalized.is_empty() {
        map.remove(installation);
    } else {
        if !map.contains_key(installation) && map.len() >= MAX_APP_ENVIRONMENT_INSTALLATIONS {
            return Err("app environment store is full");
        }
        map.insert(installation.to_owned(), normalized.into_iter().collect());
    }
    write_map(&path, &map).map_err(|_| "app environment store could not be written")
}

fn json_to_env(value: &Value) -> Option<String> {
    match value {
        Value::String(value) => Some(value.clone()),
        Value::Bool(value) => Some(if *value { "true" } else { "false" }.to_owned()),
        Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

/// Resolves manifest-declared settings that map to container environment
/// variables. Stored values win over signed defaults; unset optional values
/// without a default are omitted so the package/image default remains in
/// effect.
pub fn declared_environment(
    manifest: &AppManifest,
    installation: &InstallationId,
    store: &SqliteAppSettings,
) -> Vec<(String, String)> {
    if manifest.app_id().as_str() == "com.tailscale.server" {
        return tailscale_environment(manifest, installation, store);
    }
    let key = installation.to_string();
    let stored = match store.load(&key) {
        Ok(stored) => stored,
        Err(error) => {
            eprintln!("rumahl platform: app settings unavailable for environment: {error}");
            return Vec::new();
        }
    };
    let mut values = BTreeMap::new();
    for setting in crate::app_settings_schema::effective_settings(manifest) {
        let Some(environment) = setting.environment() else {
            continue;
        };
        let setting_key = setting.key().as_str();
        let stored_entry = stored.iter().find(|entry| entry.key == setting_key);
        let value = match setting.kind() {
            AppSettingKind::Secret => stored_entry
                .filter(|entry| entry.secret)
                .and_then(|_| store.secret(&key, setting_key).ok().flatten())
                .and_then(|bytes| String::from_utf8(bytes.to_vec()).ok())
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty()),
            _ => stored_entry
                .and_then(|entry| entry.value_text.as_deref())
                .and_then(|text| serde_json::from_str::<Value>(text).ok())
                .and_then(|value| json_to_env(&value))
                .or_else(|| {
                    setting.default_value().map(|default| match default {
                        AppSettingDefault::Text(value)
                        | AppSettingDefault::Number(value)
                        | AppSettingDefault::Select(value) => value.clone(),
                        AppSettingDefault::Boolean(value) => {
                            if *value { "true" } else { "false" }.to_owned()
                        }
                    })
                }),
        };
        if let Some(value) = value
            && valid_name(environment.as_str())
            && valid_value(&value)
        {
            values.insert(environment.as_str().to_owned(), value);
        }
    }
    values.into_iter().collect()
}

fn resolved_setting_text(
    setting: &AppSettingDeclaration,
    stored_entry: Option<&StoredAppSetting>,
    store: &SqliteAppSettings,
    installation_key: &str,
) -> Option<String> {
    let key = setting.key().as_str();
    match setting.kind() {
        AppSettingKind::Secret => stored_entry
            .filter(|entry| entry.secret)
            .and_then(|_| store.secret(installation_key, key).ok().flatten())
            .and_then(|bytes| String::from_utf8(bytes.to_vec()).ok())
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty()),
        AppSettingKind::Boolean => stored_entry
            .and_then(|entry| entry.value_text.as_deref())
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .and_then(|value| value.as_bool())
            .map(|value| if value { "true" } else { "false" }.to_owned())
            .or_else(|| match setting.default_value() {
                Some(AppSettingDefault::Boolean(value)) => {
                    Some(if *value { "true" } else { "false" }.to_owned())
                }
                _ => None,
            }),
        _ => stored_entry
            .and_then(|entry| entry.value_text.as_deref())
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .and_then(|value| json_to_env(&value))
            .or_else(|| {
                setting.default_value().map(|default| match default {
                    AppSettingDefault::Text(value)
                    | AppSettingDefault::Number(value)
                    | AppSettingDefault::Select(value) => value.clone(),
                    AppSettingDefault::Boolean(value) => {
                        if *value { "true" } else { "false" }.to_owned()
                    }
                })
            }),
    }
}

fn tailscale_environment(
    manifest: &AppManifest,
    installation: &InstallationId,
    store: &SqliteAppSettings,
) -> Vec<(String, String)> {
    let settings = crate::app_settings_schema::effective_settings(manifest);
    let installation_key = installation.to_string();
    let stored = match store.load(&installation_key) {
        Ok(stored) => stored,
        Err(error) => {
            eprintln!("rumahl platform: app settings unavailable for environment: {error}");
            return Vec::new();
        }
    };
    let value_of = |key: &str| -> Option<String> {
        let setting = settings
            .iter()
            .find(|setting| setting.key().as_str() == key)?;
        let entry = stored.iter().find(|entry| entry.key == key);
        resolved_setting_text(setting, entry, store, &installation_key)
    };
    let bool_of = |key: &str| -> Option<bool> { value_of(key).map(|value| value == "true") };
    let mut env = BTreeMap::new();
    if let Some(auth_key) = value_of("auth_key")
        && !auth_key.is_empty()
    {
        env.insert("TS_AUTHKEY".to_owned(), auth_key);
    }
    if let Some(hostname) = value_of("hostname")
        && !hostname.trim().is_empty()
    {
        env.insert("TS_HOSTNAME".to_owned(), hostname.trim().to_owned());
    }
    if let Some(accept_dns) = bool_of("accept_dns") {
        env.insert("TS_ACCEPT_DNS".to_owned(), accept_dns.to_string());
    }
    if let Some(userspace) = bool_of("userspace_networking") {
        env.insert("TS_USERSPACE".to_owned(), userspace.to_string());
    }
    if let Some(auth_once) = bool_of("auth_once") {
        env.insert("TS_AUTH_ONCE".to_owned(), auth_once.to_string());
    }
    if let Some(metrics) = bool_of("enable_metrics") {
        env.insert("TS_ENABLE_METRICS".to_owned(), metrics.to_string());
    }
    if let Some(routes) = value_of("advertise_routes") {
        env.insert("TS_ROUTES".to_owned(), routes.trim().to_owned());
    }
    let mut extra: Vec<String> = Vec::new();
    if let Some(value) = bool_of("accept_routes") {
        extra.push(format!("--accept-routes={value}"));
    }
    if let Some(value) = bool_of("advertise_connector") {
        extra.push(format!("--advertise-connector={value}"));
    }
    if let Some(value) = bool_of("advertise_exit_node") {
        extra.push(format!("--advertise-exit-node={value}"));
    }
    if let Some(tags) = value_of("advertise_tags") {
        let tags = tags.trim();
        if !tags.is_empty() {
            extra.push(format!("--advertise-tags={tags}"));
        }
    }
    if let Some(exit_node) = value_of("exit_node") {
        let exit_node = exit_node.trim();
        if !exit_node.is_empty() {
            extra.push(format!("--exit-node={exit_node}"));
            extra.push("--exit-node-allow-lan-access=true".to_owned());
        }
    }
    if let Some(value) = bool_of("snat_subnet_routes") {
        extra.push(format!("--snat-subnet-routes={value}"));
    }
    if let Some(value) = bool_of("stateful_filtering") {
        extra.push(format!("--stateful-filtering={value}"));
    }
    if let Some(login_server) = value_of("login_server") {
        let login_server = login_server.trim();
        if !login_server.is_empty() {
            extra.push(format!("--login-server={login_server}"));
        }
    }
    if let Some(user_extra) = value_of("extra_args") {
        let user_extra = user_extra.trim();
        if !user_extra.is_empty() {
            extra.push(user_extra.to_owned());
        }
    }
    if !extra.is_empty() {
        env.insert("TS_EXTRA_ARGS".to_owned(), extra.join(" "));
    }
    let mut daemon_extra = Vec::new();
    if bool_of("log_upload") == Some(false) {
        daemon_extra.push("--no-logs-no-support".to_owned());
    }
    if !daemon_extra.is_empty() {
        env.insert(
            "TS_TAILSCALED_EXTRA_ARGS".to_owned(),
            daemon_extra.join(" "),
        );
    }
    env.into_iter().collect()
}

/// Merges manifest-declared environment settings with user-configured custom
/// overrides. Custom entries win when names collide.
pub fn effective_environment(
    manifest: &AppManifest,
    installation: &InstallationId,
    store: Option<&SqliteAppSettings>,
    state_dir: &Path,
) -> Vec<(String, String)> {
    let mut values = BTreeMap::new();
    if let Some(store) = store {
        for (name, value) in declared_environment(manifest, installation, store) {
            values.insert(name, value);
        }
    }
    for (name, value) in load(state_dir, &installation.to_string()) {
        values.insert(name, value);
    }
    values.into_iter().collect()
}

/// Removes one installation's overrides (used on uninstall). Best effort.
pub fn clear_installation(state_dir: &Path, installation: &str) {
    if !valid_installation_key(installation) {
        return;
    }
    let path = app_environment_path(state_dir);
    let mut map = read_map(&path);
    if map.remove(installation).is_some() {
        let _ = write_map(&path, &map);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_names_and_values() {
        assert!(valid_name("TS_AUTHKEY"));
        assert!(valid_name("_A1"));
        assert!(!valid_name(""));
        assert!(!valid_name("1A"));
        assert!(!valid_name("A-B"));
        assert!(!valid_name("A=B"));
        assert!(valid_name(&"A".repeat(MAX_APP_ENVIRONMENT_NAME_BYTES)));
        assert!(!valid_name(&"A".repeat(MAX_APP_ENVIRONMENT_NAME_BYTES + 1)));
        assert!(valid_value("plain value"));
        assert!(valid_value(""));
        assert!(!valid_value("line\nbreak"));
        assert!(!valid_value("nul\0byte"));
        assert!(!valid_value(
            &"x".repeat(MAX_APP_ENVIRONMENT_VALUE_BYTES + 1)
        ));
    }

    #[test]
    fn sorts_and_rejects_duplicate_names_and_oversized_sets() {
        let normalized = normalize([
            ("B".to_owned(), "2".to_owned()),
            ("A".to_owned(), "1".to_owned()),
        ])
        .unwrap();
        assert_eq!(
            normalized,
            vec![
                ("A".to_owned(), "1".to_owned()),
                ("B".to_owned(), "2".to_owned())
            ]
        );
        assert!(
            normalize([
                ("A".to_owned(), "1".to_owned()),
                ("A".to_owned(), "2".to_owned())
            ])
            .is_err()
        );
        assert!(
            normalize(
                (0..=MAX_APP_ENVIRONMENT_ENTRIES)
                    .map(|index| (format!("V{index}"), "1".to_owned()))
            )
            .is_err()
        );
    }

    #[test]
    fn resolves_builtin_tailscale_settings_with_defaults_and_overrides() {
        use rumahl_core::{AppId, AppManifest, AppVersion, PublisherId, RuntimeDescriptor};
        use rumahl_persistence_sqlite::{AppSettingWrite, LocalFieldKeyProvider};
        use std::sync::Arc;

        let root = std::env::temp_dir().join(format!(
            "rumahl-env-schema-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let keys = root.join("keys");
        std::fs::create_dir_all(&keys).unwrap();
        let key = Arc::new(LocalFieldKeyProvider::open_or_create(keys.join("field.key")).unwrap());
        let store = SqliteAppSettings::open(root.join("platform.sqlite"), key).unwrap();
        let manifest = AppManifest::new(
            AppId::parse("com.tailscale.server").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 106, 6),
            "Tailscale",
            RuntimeDescriptor::container(),
        )
        .unwrap();
        let installation = InstallationId::new();
        let key_id = installation.to_string();
        let defaults = declared_environment(&manifest, &installation, &store);
        assert!(defaults.contains(&("TS_ACCEPT_DNS".to_owned(), "true".to_owned())));
        assert!(defaults.contains(&("TS_USERSPACE".to_owned(), "false".to_owned())));
        assert!(!defaults.iter().any(|(name, _)| name == "TS_AUTHKEY"));

        store
            .set(
                &key_id,
                "accept_dns",
                AppSettingWrite::Plain("false".to_owned()),
            )
            .unwrap();
        store
            .set(
                &key_id,
                "auth_key",
                AppSettingWrite::Secret(b"tskey-auth-example".to_vec()),
            )
            .unwrap();
        let configured = declared_environment(&manifest, &installation, &store);
        assert!(configured.contains(&("TS_ACCEPT_DNS".to_owned(), "false".to_owned())));
        assert!(configured.contains(&("TS_AUTHKEY".to_owned(), "tskey-auth-example".to_owned())));

        save(
            &root,
            &key_id,
            &[("TS_ACCEPT_DNS".to_owned(), "true".to_owned())],
        )
        .unwrap();
        let effective = effective_environment(&manifest, &installation, Some(&store), &root);
        assert!(effective.contains(&("TS_ACCEPT_DNS".to_owned(), "true".to_owned())));
        assert!(effective.contains(&("TS_AUTHKEY".to_owned(), "tskey-auth-example".to_owned())));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn round_trips_through_an_owner_only_file() {
        let root = std::env::temp_dir().join(format!(
            "rumahl-env-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let installation = "01990000-0000-7000-8000-000000000001";
        save(
            &root,
            installation,
            &[
                ("TS_ROUTES".to_owned(), "192.168.0.0/16".to_owned()),
                ("TS_AUTHKEY".to_owned(), "tskey-auth-example".to_owned()),
            ],
        )
        .unwrap();
        let loaded = load(&root, installation);
        assert_eq!(
            loaded,
            vec![
                ("TS_AUTHKEY".to_owned(), "tskey-auth-example".to_owned()),
                ("TS_ROUTES".to_owned(), "192.168.0.0/16".to_owned())
            ]
        );
        let metadata = std::fs::metadata(app_environment_path(&root)).unwrap();
        assert_eq!(metadata.permissions().mode() & 0o077, 0);
        save(&root, installation, &[]).unwrap();
        assert!(load(&root, installation).is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }
}
