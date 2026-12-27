//! Persistent per-app memory limits and their live cgroup v2 control API.
//!
//! The limit is stored on the persistent data volume keyed by installation id.
//! Runtime preparation reads the same file, so a changed limit survives
//! reboots and is also applied to already created container apps through the
//! supervisor's `docker container update` path.
use crate::{
    AppAccessError, GatewayState, ShellBackendError, ShellIdentity,
    server::{administrator, authenticate, credential, error as http_error, secure_headers},
};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path as UrlPath, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use rumahl_core::InstallationId;
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
};

pub const MIN_APP_MEMORY_BYTES: u64 = 64 * 1024 * 1024;
/// An app using at least this share of its current limit triggers automatic
/// growth toward the OS app budget.
pub const AUTO_GROW_THRESHOLD_PERCENT: u64 = 75;
/// Memory the OS keeps for its own services and page cache: 25% of RAM,
/// clamped to between 512 MiB and 2 GiB.
const MIN_OS_RESERVE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_OS_RESERVE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const APP_MEMORY_FILE: &str = "app-memory.json";
const FALLBACK_TOTAL_MEMORY_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_MEMORY_FILE_BYTES: usize = 256 * 1024;
const MAX_APP_MEMORY_ENTRIES: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppMemoryInfo {
    pub total_memory_bytes: u64,
    pub reserved_bytes: u64,
    pub minimum_bytes: u64,
    pub maximum_bytes: u64,
    pub automatic_bytes: u64,
    pub configured_bytes: Option<u64>,
    pub limit_bytes: u64,
}

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new().route(
        "/api/v1/shell/apps/{id}/memory",
        get(memory)
            .put(update_memory)
            .layer(DefaultBodyLimit::max(4096)),
    )
}

fn memory_path(state_dir: &Path) -> PathBuf {
    state_dir.join(APP_MEMORY_FILE)
}

/// Total physical RAM in bytes, with a conservative fallback when `/proc`
/// cannot be read (development and test environments).
pub fn total_memory_bytes() -> u64 {
    let Ok(text) = std::fs::read_to_string("/proc/meminfo") else {
        return FALLBACK_TOTAL_MEMORY_BYTES;
    };
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        if matches!(parts.next(), Some("MemTotal:"))
            && let Some(kb) = parts.next().and_then(|value| value.parse::<u64>().ok())
        {
            return kb.saturating_mul(1024).max(MIN_APP_MEMORY_BYTES);
        }
    }
    FALLBACK_TOTAL_MEMORY_BYTES
}

/// RAM kept outside the app budget so rumahl OS services, the kernel and page
/// cache cannot be starved by container memory limits.
pub fn os_reserved_bytes(total: u64) -> u64 {
    let total = total.max(MIN_APP_MEMORY_BYTES);
    let desired = (total / 4).clamp(MIN_OS_RESERVE_BYTES, MAX_OS_RESERVE_BYTES);
    desired.min(total.saturating_sub(MIN_APP_MEMORY_BYTES))
}

/// Maximum RAM a single app may be granted after reserving OS memory.
pub fn app_memory_budget(total: u64) -> u64 {
    total
        .max(MIN_APP_MEMORY_BYTES)
        .saturating_sub(os_reserved_bytes(total))
        .max(MIN_APP_MEMORY_BYTES)
}

/// The automatic per-app budget follows the full app budget (RAM minus the
/// OS reserve), with no artificial cap. A large app can therefore use more
/// than 16 GiB whenever the device has the memory, without a manual change.
pub fn automatic_app_memory_bytes(total: u64) -> u64 {
    app_memory_budget(total)
}

/// Computes the next limit when a running app reaches the growth threshold of
/// a custom (or previously grown) lower limit. The result never exceeds the
/// app budget, so the OS reserve remains untouched. `None` means no growth is
/// needed or the app is already at the budget.
pub fn planned_app_memory_growth(
    state_dir: &Path,
    installation: &str,
    used_bytes: u64,
) -> Option<u64> {
    if used_bytes == 0 {
        return None;
    }
    let info = app_memory_info(state_dir, installation);
    if info.limit_bytes >= info.maximum_bytes {
        return None;
    }
    let threshold = info.limit_bytes.saturating_mul(AUTO_GROW_THRESHOLD_PERCENT) / 100;
    if used_bytes < threshold {
        return None;
    }
    let doubled = info.limit_bytes.saturating_mul(2);
    let headroom = used_bytes.saturating_add((info.maximum_bytes / 8).max(MIN_APP_MEMORY_BYTES));
    let next = doubled.max(headroom).min(info.maximum_bytes);
    (next > info.limit_bytes).then_some(next)
}

fn valid_installation_key(value: &str) -> bool {
    !value.is_empty() && value.len() <= 64 && !value.chars().any(char::is_control)
}

fn read_map(path: &Path) -> BTreeMap<String, u64> {
    let Ok(metadata) = std::fs::metadata(path) else {
        return BTreeMap::new();
    };
    if metadata.len() > MAX_MEMORY_FILE_BYTES as u64 {
        return BTreeMap::new();
    }
    let Ok(bytes) = std::fs::read(path) else {
        return BTreeMap::new();
    };
    let Ok(Value::Object(object)) = serde_json::from_slice::<Value>(&bytes) else {
        return BTreeMap::new();
    };
    let mut limits = BTreeMap::new();
    for (installation, value) in object {
        if limits.len() >= MAX_APP_MEMORY_ENTRIES {
            break;
        }
        if let Some(bytes) = value.as_u64()
            && valid_installation_key(&installation)
            && bytes >= MIN_APP_MEMORY_BYTES
        {
            limits.insert(installation, bytes);
        }
    }
    limits
}

fn write_map(path: &Path, limits: &BTreeMap<String, u64>) -> std::io::Result<()> {
    let Some(parent) = path.parent() else {
        return Err(std::io::Error::other(
            "app memory store has no parent directory",
        ));
    };
    std::fs::create_dir_all(parent)?;
    let mut entries = Map::new();
    for (installation, bytes) in limits.iter().take(MAX_APP_MEMORY_ENTRIES) {
        entries.insert(installation.clone(), Value::Number((*bytes).into()));
    }
    let body = serde_json::to_vec(&Value::Object(entries))
        .map_err(|_| std::io::Error::other("app memory store could not be encoded"))?;
    let temporary = parent.join(format!(".app-memory.{}.tmp", std::process::id()));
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

pub fn configured_app_memory_limit(state_dir: &Path, installation: &str) -> Option<u64> {
    if !valid_installation_key(installation) {
        return None;
    }
    read_map(&memory_path(state_dir)).get(installation).copied()
}

pub fn app_memory_info(state_dir: &Path, installation: &str) -> AppMemoryInfo {
    let total = total_memory_bytes();
    let reserved_bytes = os_reserved_bytes(total);
    let maximum_bytes = app_memory_budget(total);
    let automatic_bytes = automatic_app_memory_bytes(total);
    let configured_bytes = configured_app_memory_limit(state_dir, installation)
        .map(|value| value.clamp(MIN_APP_MEMORY_BYTES, maximum_bytes));
    AppMemoryInfo {
        total_memory_bytes: total,
        reserved_bytes,
        minimum_bytes: MIN_APP_MEMORY_BYTES,
        maximum_bytes,
        automatic_bytes,
        configured_bytes,
        limit_bytes: configured_bytes
            .unwrap_or(automatic_bytes)
            .min(maximum_bytes),
    }
}

/// The effective limit used when the runtime supervisor prepares a container.
pub fn effective_app_memory_limit(state_dir: &Path, installation: &str) -> u64 {
    app_memory_info(state_dir, installation).limit_bytes
}

pub fn set_configured_app_memory_limit(
    state_dir: &Path,
    installation: &str,
    bytes: Option<u64>,
) -> std::io::Result<()> {
    if !valid_installation_key(installation) {
        return Err(std::io::Error::other("invalid installation id"));
    }
    let path = memory_path(state_dir);
    let mut limits = read_map(&path);
    match bytes {
        Some(value) => {
            if !(MIN_APP_MEMORY_BYTES..=app_memory_budget(total_memory_bytes())).contains(&value) {
                return Err(std::io::Error::other("memory limit out of range"));
            }
            if !limits.contains_key(installation) && limits.len() >= MAX_APP_MEMORY_ENTRIES {
                return Err(std::io::Error::other("app memory store is full"));
            }
            limits.insert(installation.to_owned(), value);
        }
        None => {
            limits.remove(installation);
        }
    }
    write_map(&path, &limits)
}

pub fn clear_app_memory_limit(state_dir: &Path, installation: &str) {
    let path = memory_path(state_dir);
    let mut limits = read_map(&path);
    if limits.remove(installation).is_some() {
        let _ = write_map(&path, &limits);
    }
}

#[allow(clippy::result_large_err)]
async fn identity_of(
    state: &Arc<GatewayState>,
    headers: &HeaderMap,
) -> Result<ShellIdentity, Response> {
    let token = credential(headers).map_err(|_| http_error(StatusCode::UNAUTHORIZED))?;
    authenticate(state, &token).await.map_err(|value| {
        http_error(match value {
            ShellBackendError::Unauthorized => StatusCode::UNAUTHORIZED,
            ShellBackendError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        })
    })
}

#[allow(clippy::result_large_err)]
fn container_app_exists(
    apps: &Arc<crate::AppAccess>,
    identity: ShellIdentity,
    id: &str,
    installation: &str,
) -> Result<(), Response> {
    let catalog = apps.catalog(identity).map_err(crate::app_error)?;
    let Some(app) = catalog
        .into_iter()
        .find(|app| app.id == id && app.installation_id.to_string() == installation)
    else {
        return Err(http_error(StatusCode::NOT_FOUND));
    };
    if app.runtime != "container" {
        return Err(http_error(StatusCode::BAD_REQUEST));
    }
    Ok(())
}

fn response_for(
    state_dir: &Path,
    id: &str,
    installation: &str,
    usage: Option<u64>,
    runtime_state: Option<&str>,
) -> Response {
    let info = app_memory_info(state_dir, installation);
    let mut response = axum::Json(json!({
        "memoryVersion": 1,
        "id": id,
        "installationId": installation,
        "limitBytes": info.limit_bytes,
        "configuredBytes": info.configured_bytes,
        "automaticBytes": info.automatic_bytes,
        "minimumBytes": info.minimum_bytes,
        "maximumBytes": info.maximum_bytes,
        "totalMemoryBytes": info.total_memory_bytes,
        "reservedBytes": info.reserved_bytes,
        "usedBytes": usage,
        "state": runtime_state,
    }))
    .into_response();
    secure_headers(&mut response);
    response
}

async fn memory(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<std::collections::HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let identity = match identity_of(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if query.len() != 1 {
        return http_error(StatusCode::BAD_REQUEST);
    }
    let Some(installation) = query.get("installationId").cloned() else {
        return http_error(StatusCode::BAD_REQUEST);
    };
    if InstallationId::parse(&installation).is_err() {
        return http_error(StatusCode::BAD_REQUEST);
    }
    let Some(state_dir) = state.state_dir.clone() else {
        return http_error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let Some(apps) = state.apps.clone() else {
        return http_error(StatusCode::SERVICE_UNAVAILABLE);
    };
    if let Err(response) = container_app_exists(&apps, identity, &id, &installation) {
        return response;
    }
    let id_for_task = id.clone();
    let installation_for_task = installation.clone();
    let result = tokio::task::spawn_blocking(move || {
        let usage = apps
            .runtime_monitor(identity, &id_for_task, &installation_for_task, true)
            .ok();
        let (runtime_state, memory_used) = match usage {
            Some((runtime, usage)) => (
                Some(runtime.as_str().to_owned()),
                usage.map(|usage| usage.memory_bytes),
            ),
            None => (None, None),
        };
        response_for(
            &state_dir,
            &id,
            &installation,
            memory_used,
            runtime_state.as_deref(),
        )
    })
    .await;
    match result {
        Ok(response) => response,
        Err(_) => http_error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn update_memory(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return http_error(StatusCode::FORBIDDEN);
    }
    if headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return http_error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    if body.len() > 4096 {
        return http_error(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let identity = match identity_of(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if !administrator(&state, identity.user_id).await {
        return http_error(StatusCode::FORBIDDEN);
    }
    let Ok(Value::Object(object)) = serde_json::from_slice::<Value>(&body) else {
        return http_error(StatusCode::BAD_REQUEST);
    };
    if object.len() != 2
        || object
            .keys()
            .any(|key| key != "installationId" && key != "limitBytes")
    {
        return http_error(StatusCode::BAD_REQUEST);
    }
    let Some(installation) = object
        .get("installationId")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return http_error(StatusCode::BAD_REQUEST);
    };
    if InstallationId::parse(&installation).is_err() {
        return http_error(StatusCode::BAD_REQUEST);
    }
    let limit = match object.get("limitBytes") {
        Some(Value::Null) => None,
        Some(Value::Number(number)) => match number.as_u64() {
            Some(value) => Some(value),
            None => return http_error(StatusCode::BAD_REQUEST),
        },
        _ => return http_error(StatusCode::BAD_REQUEST),
    };
    let Some(state_dir) = state.state_dir.clone() else {
        return http_error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let info = app_memory_info(&state_dir, &installation);
    if let Some(value) = limit
        && !(info.minimum_bytes..=info.maximum_bytes).contains(&value)
    {
        return http_error(StatusCode::BAD_REQUEST);
    }
    let Some(apps) = state.apps.clone() else {
        return http_error(StatusCode::SERVICE_UNAVAILABLE);
    };
    if let Err(response) = container_app_exists(&apps, identity, &id, &installation) {
        return response;
    }
    let previous = app_memory_info(&state_dir, &installation).configured_bytes;
    if set_configured_app_memory_limit(&state_dir, &installation, limit).is_err() {
        return http_error(StatusCode::SERVICE_UNAVAILABLE);
    }
    let effective = app_memory_info(&state_dir, &installation).limit_bytes;
    let id_for_call = id.clone();
    let installation_for_call = installation.clone();
    let apps_for_call = apps.clone();
    let applied = match tokio::task::spawn_blocking(move || {
        apps_for_call.set_app_memory_limit(
            identity,
            &id_for_call,
            &installation_for_call,
            effective,
        )
    })
    .await
    {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(AppAccessError::Unavailable),
    };
    if let Err(error) = applied {
        let _ = set_configured_app_memory_limit(&state_dir, &installation, previous);
        return crate::app_error(error);
    }
    let id_for_task = id.clone();
    let installation_for_task = installation.clone();
    let state_dir_for_task = state_dir.clone();
    let result = tokio::task::spawn_blocking(move || {
        let usage = apps
            .runtime_monitor(identity, &id_for_task, &installation_for_task, true)
            .ok();
        let (runtime_state, memory_used) = match usage {
            Some((runtime, usage)) => (
                Some(runtime.as_str().to_owned()),
                usage.map(|usage| usage.memory_bytes),
            ),
            None => (None, None),
        };
        response_for(
            &state_dir_for_task,
            &id,
            &installation,
            memory_used,
            runtime_state.as_deref(),
        )
    })
    .await;
    match result {
        Ok(response) => response,
        Err(_) => http_error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_budget_follows_all_ram_outside_the_os_reserve() {
        let gib = 1024 * 1024 * 1024;
        // 2 GiB: 512 MiB OS reserve, automatic follows the 1.5 GiB app budget.
        assert_eq!(os_reserved_bytes(2 * gib), 512 * 1024 * 1024);
        assert_eq!(app_memory_budget(2 * gib), 3 * gib / 2);
        assert_eq!(automatic_app_memory_bytes(2 * gib), 3 * gib / 2);
        // A large device can grant more than 16 GiB without a manual limit.
        assert_eq!(os_reserved_bytes(64 * gib), 2 * gib);
        assert_eq!(automatic_app_memory_bytes(64 * gib), 62 * gib);
        assert!(automatic_app_memory_bytes(64 * gib) > 16 * gib);
        // The reserve never removes the minimum app budget on tiny systems.
        assert_eq!(os_reserved_bytes(128 * 1024 * 1024), 64 * 1024 * 1024);
        assert_eq!(
            automatic_app_memory_bytes(128 * 1024 * 1024),
            64 * 1024 * 1024
        );
    }

    #[test]
    fn custom_limits_grow_automatically_before_they_can_starve_an_app() {
        let temp = tempfile::tempdir().unwrap();
        let state = temp.path().join("state");
        let key = "01990000-0000-7000-8000-000000000001";
        let info = app_memory_info(&state, key);
        let budget = info.maximum_bytes;
        let small = (budget / 4).max(MIN_APP_MEMORY_BYTES);
        if small >= budget {
            return;
        }
        set_configured_app_memory_limit(&state, key, Some(small)).unwrap();

        // Below the threshold nothing changes.
        assert_eq!(planned_app_memory_growth(&state, key, small / 4), None);
        // At 75 % the limit doubles (bounded by the app budget) with headroom.
        let grown = planned_app_memory_growth(&state, key, small * 3 / 4 + 1).unwrap();
        assert!(grown > small && grown <= budget);
        assert_eq!(grown, (small * 2).min(budget));
        // Once at the app budget, no further growth is possible or needed.
        set_configured_app_memory_limit(&state, key, Some(budget)).unwrap();
        assert_eq!(planned_app_memory_growth(&state, key, budget / 2), None);
        // The automatic mode already uses the full budget.
        set_configured_app_memory_limit(&state, key, None).unwrap();
        assert_eq!(planned_app_memory_growth(&state, key, budget / 2), None);
    }

    #[test]
    fn persists_configured_limits_and_resets_to_automatic() {
        let temp = tempfile::tempdir().unwrap();
        let state = temp.path().join("state");
        let key = "01990000-0000-7000-8000-000000000001";
        let initial = app_memory_info(&state, key);
        assert_eq!(initial.configured_bytes, None);
        assert_eq!(initial.limit_bytes, initial.automatic_bytes);

        let limit = initial.automatic_bytes;
        set_configured_app_memory_limit(&state, key, Some(limit)).unwrap();
        let configured = app_memory_info(&state, key);
        assert_eq!(configured.configured_bytes, Some(limit));
        assert_eq!(configured.limit_bytes, limit);

        set_configured_app_memory_limit(&state, key, None).unwrap();
        assert_eq!(app_memory_info(&state, key).configured_bytes, None);
    }

    #[test]
    fn rejects_limits_outside_the_allowed_range() {
        let temp = tempfile::tempdir().unwrap();
        let key = "01990000-0000-7000-8000-000000000001";
        let total = total_memory_bytes();
        let budget = app_memory_budget(total);
        assert!(set_configured_app_memory_limit(temp.path(), key, Some(1024)).is_err());
        assert!(
            set_configured_app_memory_limit(temp.path(), key, Some(budget + 1024 * 1024)).is_err()
        );
        // A limit equal to total RAM is rejected because the OS reserve stays
        // outside the app budget.
        assert!(set_configured_app_memory_limit(temp.path(), key, Some(total)).is_err());
        assert!(set_configured_app_memory_limit(temp.path(), key, Some(budget)).is_ok());
    }
}
