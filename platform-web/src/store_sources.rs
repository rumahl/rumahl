//! OS-owned store sources and the server-side update check.
//!
//! The source list belongs to the platform, not to a browser profile: it is
//! stored per user in the state directory (like the store certificate trust)
//! and used by the update check, which fetches the indexes, compares them with
//! the installed catalog and returns the available updates.

use crate::server::{authenticate, credential, error, secure_headers, valid_origin};
use crate::{GatewayState, ShellIdentity};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Query, State},
    http::{HeaderMap, StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

const FILE: &str = "store-sources.json";
const POLICY_FILE: &str = "store-updates.json";
const FORMAT_VERSION: u32 = 1;
const MAX_USERS: usize = 256;
const MAX_SOURCES: usize = 16;
const MAX_NAME: usize = 64;
const MAX_URL: usize = 2048;
const MAX_FILE_BYTES: u64 = 512 * 1024;
const MAX_INDEX_APPS: usize = 512;
const MAX_INDEX_RELEASES: usize = 256;
const MAX_INDEX_LINES: usize = 16;
const MAX_POLICY_APPS: usize = 512;
const MAX_INDEX_BYTES: usize = 2 * 1024 * 1024;
/// The official rumahl store. It is present until the account saves its own
/// source list, so the store, the update check and the scheduler work on a
/// fresh device without waiting for a browser to seed the list.
pub(crate) const OFFICIAL_STORE_URL: &str = "https://store.rumahl.com/api/catalog";
pub(crate) const OFFICIAL_STORE_NAME: &str = "rumahl store";
/// Serializes source-file writes in this process.
static WRITE: Mutex<()> = Mutex::new(());

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new()
        .route(
            "/api/v1/shell/store/sources",
            get(sources_load)
                .put(sources_save)
                .layer(DefaultBodyLimit::max(32 * 1024)),
        )
        .route(
            "/api/v1/shell/store/updates",
            get(policy_load)
                .put(policy_save)
                .layer(DefaultBodyLimit::max(64 * 1024)),
        )
        .route("/api/v1/shell/store/updates/state", get(updates_state))
        .route(
            "/api/v1/shell/store/updates/check",
            post(updates_check).layer(DefaultBodyLimit::max(2048)),
        )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct SourceEntry {
    pub url: String,
    pub name: String,
    pub kind: String,
    pub enabled: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SourceDocument {
    format_version: u32,
    entries: Vec<UserSources>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct UserSources {
    user_id: String,
    sources: Vec<SourceEntry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct UpdatePolicy {
    pub all: bool,
    pub apps: std::collections::BTreeMap<String, bool>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PolicyDocument {
    format_version: u32,
    entries: Vec<UserPolicy>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct UserPolicy {
    user_id: String,
    policy: UpdatePolicy,
}

#[derive(Debug, Deserialize)]
struct DeviceQuery {
    device: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SaveRequest {
    sources: Vec<SourceEntry>,
}

fn document_path(state_dir: &Path) -> PathBuf {
    state_dir.join(FILE)
}

fn load_document(path: &Path) -> Result<SourceDocument, ()> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(SourceDocument {
                format_version: FORMAT_VERSION,
                entries: Vec::new(),
            });
        }
        Err(_) => return Err(()),
    };
    if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
        return Err(());
    }
    let bytes = fs::read(path).map_err(|_| ())?;
    let document: SourceDocument = serde_json::from_slice(&bytes).map_err(|_| ())?;
    if document.format_version != FORMAT_VERSION
        || document.entries.len() > MAX_USERS
        || document.entries.iter().any(|entry| {
            entry.user_id.is_empty()
                || entry.sources.len() > MAX_SOURCES
                || entry
                    .sources
                    .iter()
                    .any(|source| !valid_source(source, true))
        })
    {
        return Err(());
    }
    Ok(document)
}

fn save_document(path: &Path, document: &SourceDocument) -> Result<(), ()> {
    let bytes = serde_json::to_vec_pretty(document).map_err(|_| ())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(());
    }
    let temporary = path.with_file_name(format!(
        ".{FILE}.{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
        return Err(());
    }
    Ok(())
}

fn valid_source(source: &SourceEntry, allow_http: bool) -> bool {
    !source.name.trim().is_empty()
        && source.name.chars().count() <= MAX_NAME
        && matches!(source.kind.as_str(), "website" | "github")
        && source.url.len() <= MAX_URL
        && crate::store::source_url(&source.url, allow_http).is_some()
}

/// The source list the platform uses until the account saves its own. The
/// official store is a fixed first-party origin, never user-supplied.
pub(crate) fn default_sources() -> Vec<SourceEntry> {
    vec![SourceEntry {
        url: OFFICIAL_STORE_URL.to_owned(),
        name: OFFICIAL_STORE_NAME.to_owned(),
        kind: "website".to_owned(),
        enabled: true,
    }]
}

fn sources_for(state_dir: Option<&Path>, user_id: &str) -> Result<Vec<SourceEntry>, ()> {
    let Some(state_dir) = state_dir else {
        return Err(());
    };
    let document = load_document(&document_path(state_dir))?;
    Ok(document
        .entries
        .into_iter()
        .find(|entry| entry.user_id == user_id)
        .map(|entry| entry.sources)
        .unwrap_or_else(default_sources))
}

fn store_sources(
    state_dir: &Path,
    user_id: &str,
    sources: Vec<SourceEntry>,
) -> Result<Vec<SourceEntry>, ()> {
    let _guard = WRITE.lock().map_err(|_| ())?;
    let path = document_path(state_dir);
    let mut document = load_document(&path)?;
    // Keep the user's order; drop only repeated URLs.
    let mut stored: Vec<SourceEntry> = Vec::new();
    for source in sources {
        if !stored.iter().any(|item| item.url == source.url) {
            stored.push(source);
        }
    }
    document.entries.retain(|entry| entry.user_id != user_id);
    if document.entries.len() >= MAX_USERS {
        document.entries.remove(0);
    }
    document.entries.push(UserSources {
        user_id: user_id.to_owned(),
        sources: stored.clone(),
    });
    save_document(&path, &document)?;
    Ok(stored)
}

fn policy_path(state_dir: &Path) -> PathBuf {
    state_dir.join(POLICY_FILE)
}

fn load_policy_document(path: &Path) -> Result<PolicyDocument, ()> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(PolicyDocument {
                format_version: FORMAT_VERSION,
                entries: Vec::new(),
            });
        }
        Err(_) => return Err(()),
    };
    if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
        return Err(());
    }
    let bytes = fs::read(path).map_err(|_| ())?;
    let document: PolicyDocument = serde_json::from_slice(&bytes).map_err(|_| ())?;
    if document.format_version != FORMAT_VERSION
        || document.entries.len() > MAX_USERS
        || document
            .entries
            .iter()
            .any(|entry| entry.user_id.is_empty() || entry.policy.apps.len() > MAX_POLICY_APPS)
    {
        return Err(());
    }
    Ok(document)
}

fn save_policy_document(path: &Path, document: &PolicyDocument) -> Result<(), ()> {
    let bytes = serde_json::to_vec_pretty(document).map_err(|_| ())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(());
    }
    let temporary = path.with_file_name(format!(
        ".{POLICY_FILE}.{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
        return Err(());
    }
    Ok(())
}

pub(crate) fn policy_for(state_dir: Option<&Path>, user_id: &str) -> Result<UpdatePolicy, ()> {
    let Some(state_dir) = state_dir else {
        return Err(());
    };
    let document = load_policy_document(&policy_path(state_dir))?;
    Ok(document
        .entries
        .into_iter()
        .find(|entry| entry.user_id == user_id)
        .map(|entry| entry.policy)
        .unwrap_or_default())
}

pub(crate) fn store_policy(
    state_dir: &Path,
    user_id: &str,
    policy: UpdatePolicy,
) -> Result<UpdatePolicy, ()> {
    let _guard = WRITE.lock().map_err(|_| ())?;
    let path = policy_path(state_dir);
    let mut document = load_policy_document(&path)?;
    document.entries.retain(|entry| entry.user_id != user_id);
    if document.entries.len() >= MAX_USERS {
        document.entries.remove(0);
    }
    document.entries.push(UserPolicy {
        user_id: user_id.to_owned(),
        policy: policy.clone(),
    });
    save_policy_document(&path, &document)?;
    Ok(policy)
}

/// Session identity for GET requests (no Origin header is sent for same-origin GETs).
async fn session_identity(
    state: &Arc<GatewayState>,
    headers: &HeaderMap,
) -> Result<ShellIdentity, Response> {
    let token = credential(headers).map_err(|_| error(StatusCode::UNAUTHORIZED))?;
    authenticate(state, &token)
        .await
        .map_err(|_| error(StatusCode::UNAUTHORIZED))
}

/// Write identity: session plus same-origin JSON POST/PUT checks.
async fn write_identity(
    state: &Arc<GatewayState>,
    headers: &HeaderMap,
) -> Result<ShellIdentity, Response> {
    if !valid_origin(headers, &state.config.public_origin) {
        return Err(error(StatusCode::FORBIDDEN));
    }
    if headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return Err(error(StatusCode::UNSUPPORTED_MEDIA_TYPE));
    }
    session_identity(state, headers).await
}

async fn allow_http_for(
    state: &Arc<GatewayState>,
    identity: &ShellIdentity,
    device: Option<&str>,
) -> bool {
    crate::store::developer_mode(state, identity, device).await
}

fn json_response(value: Value) -> Response {
    let mut response = axum::Json(value).into_response();
    secure_headers(&mut response);
    response
}

async fn sources_load(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<DeviceQuery>,
    headers: HeaderMap,
) -> Response {
    let identity = match session_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    // The scheduler uses the newest session/device to keep checking on its own.
    crate::store_scheduler::remember(identity.user_id, query.device.as_deref());
    let user_id = identity.user_id.to_string();
    match sources_for(state.state_dir.as_deref(), &user_id) {
        Ok(sources) => json_response(json!({
            "storeSourcesVersion": 1,
            "sources": sources,
        })),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn sources_save(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<DeviceQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let identity = match write_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    let Some(state_dir) = state.state_dir.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let Ok(request) = serde_json::from_slice::<SaveRequest>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    if request.sources.len() > MAX_SOURCES {
        return error(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let allow_http = allow_http_for(&state, &identity, query.device.as_deref()).await;
    if request
        .sources
        .iter()
        .any(|source| !valid_source(source, allow_http))
    {
        return error(StatusCode::BAD_REQUEST);
    }
    let user_id = identity.user_id.to_string();
    match store_sources(&state_dir, &user_id, request.sources) {
        Ok(sources) => {
            crate::store_scheduler::remember(identity.user_id, query.device.as_deref());
            crate::store_scheduler::trigger(identity.user_id);
            json_response(json!({
                "storeSourcesVersion": 1,
                "sources": sources,
            }))
        }
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

fn version_parts(value: &str) -> Vec<u64> {
    let clean = value.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next().unwrap_or("");
    core.split('.')
        .map(|part| {
            part.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .unwrap_or(0)
        })
        .collect()
}

fn compare_versions(left: &str, right: &str) -> std::cmp::Ordering {
    let a = version_parts(left);
    let b = version_parts(right);
    let length = a.len().max(b.len());
    for index in 0..length {
        let one = a.get(index).copied().unwrap_or(0);
        let two = b.get(index).copied().unwrap_or(0);
        if one != two {
            return one.cmp(&two);
        }
    }
    std::cmp::Ordering::Equal
}

#[derive(Clone)]
struct IndexRelease {
    version: String,
    package_url: String,
    line: String,
    channel: String,
}

#[derive(Clone)]
struct IndexLine {
    id: String,
    label: String,
    channel: String,
    version: String,
    package_url: String,
    status: String,
    maintained: bool,
    recommended: bool,
}

struct IndexApp {
    id: String,
    title: String,
    version: String,
    releases: Vec<IndexRelease>,
    lines: Vec<IndexLine>,
}

/// Calendar versions such as `2026.12.2` share the `2026.12` line; every
/// other scheme uses its major number.
fn line_for_version(version: &str) -> String {
    let parts = version_parts(version);
    if parts.len() >= 2 && parts[0] >= 2000 {
        return format!("{}.{}", parts[0], parts[1]);
    }
    parts.first().copied().unwrap_or(0).to_string()
}

fn bounded_text(value: Option<&Value>, max: usize) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty() && text.len() <= max)
        .map(str::to_owned)
}

fn parse_releases(app: &Map<String, Value>, version: &str, package_url: &str) -> Vec<IndexRelease> {
    let mut releases: Vec<IndexRelease> = Vec::new();
    if let Some(items) = app.get("versionHistory").and_then(Value::as_array) {
        for item in items.iter().take(MAX_INDEX_RELEASES) {
            let Some(entry) = item.as_object() else {
                continue;
            };
            let (Some(release_version), Some(release_url)) = (
                bounded_text(entry.get("version"), 128),
                bounded_text(entry.get("packageUrl"), MAX_URL),
            ) else {
                continue;
            };
            let line = bounded_text(entry.get("line"), 64)
                .unwrap_or_else(|| line_for_version(&release_version));
            let channel =
                bounded_text(entry.get("channel"), 32).unwrap_or_else(|| "stable".to_owned());
            releases.push(IndexRelease {
                version: release_version,
                package_url: release_url,
                line,
                channel,
            });
        }
    }
    if !releases.iter().any(|release| release.version == version) {
        releases.push(IndexRelease {
            version: version.to_owned(),
            package_url: package_url.to_owned(),
            line: line_for_version(version),
            channel: "stable".to_owned(),
        });
    }
    releases
}

fn parse_lines(app: &Map<String, Value>, releases: &[IndexRelease], version: &str) -> Vec<IndexLine> {
    let mut lines = Vec::new();
    let Some(items) = app.get("releaseLines").and_then(Value::as_array) else {
        return derive_line(releases, version);
    };
    for item in items.iter().take(MAX_INDEX_LINES) {
        let Some(entry) = item.as_object() else {
            continue;
        };
        let (Some(id), Some(version)) = (
            bounded_text(entry.get("id"), 64),
            bounded_text(entry.get("version"), 128),
        ) else {
            continue;
        };
        let Some(package_url) = bounded_text(entry.get("packageUrl"), MAX_URL).or_else(|| {
            releases
                .iter()
                .find(|release| release.version == version)
                .map(|release| release.package_url.clone())
        }) else {
            continue;
        };
        lines.push(IndexLine {
            id,
            label: bounded_text(entry.get("label"), 64).unwrap_or_default(),
            channel: bounded_text(entry.get("channel"), 32)
                .unwrap_or_else(|| "stable".to_owned()),
            version,
            package_url,
            status: bounded_text(entry.get("status"), 16)
                .unwrap_or_else(|| "active".to_owned()),
            maintained: entry
                .get("maintained")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            recommended: entry
                .get("recommended")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        });
    }
    if lines.is_empty() {
        return derive_line(releases, version);
    }
    lines
}

/// Older indexes carry only the top-level version. Treat it as the single
/// recommended line so those sources keep receiving updates.
fn derive_line(releases: &[IndexRelease], version: &str) -> Vec<IndexLine> {
    releases
        .iter()
        .find(|release| release.version == version)
        .map(|release| IndexLine {
            id: release.line.clone(),
            label: String::new(),
            channel: release.channel.clone(),
            version: release.version.clone(),
            package_url: release.package_url.clone(),
            status: "active".to_owned(),
            maintained: true,
            recommended: true,
        })
        .into_iter()
        .collect()
}

fn parse_index(bytes: &[u8]) -> Option<Vec<IndexApp>> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let object = value.as_object()?;
    if object.get("storeVersion")?.as_i64()? != 1 {
        return None;
    }
    let apps = object.get("apps")?.as_array()?;
    if apps.len() > MAX_INDEX_APPS {
        return None;
    }
    let mut parsed = Vec::with_capacity(apps.len());
    for item in apps {
        let app = item.as_object()?;
        let id = app.get("id")?.as_str()?;
        let title = app.get("title")?.as_str()?;
        let version = app.get("version")?.as_str()?;
        let package_url = app.get("packageUrl")?.as_str()?;
        if id.is_empty()
            || id.len() > 255
            || title.is_empty()
            || version.is_empty()
            || package_url.is_empty()
            || package_url.len() > MAX_URL
        {
            return None;
        }
        let releases = parse_releases(app, version, package_url);
        let lines = parse_lines(app, &releases, version);
        parsed.push(IndexApp {
            id: id.to_owned(),
            title: title.chars().take(256).collect(),
            version: version.chars().take(128).collect(),
            releases,
            lines,
        });
    }
    Some(parsed)
}

fn update_kind(installed: &str, target: &str, installed_line: &str, target_line: &str) -> &'static str {
    if installed_line != target_line {
        return "major";
    }
    let a = version_parts(installed);
    let b = version_parts(target);
    if a.first() != b.first() {
        return "major";
    }
    if a.get(1) != b.get(1) {
        return "minor";
    }
    "patch"
}

/// Selects the newest release of the line the installation already follows.
/// When that line is gone, the recommended line is the only offered upgrade.
fn update_target<'a>(
    app: &'a IndexApp,
    installed_version: &str,
) -> Option<(&'a IndexLine, &'static str)> {
    let installed = app
        .releases
        .iter()
        .find(|release| release.version == installed_version);
    let installed_line = installed
        .map(|release| release.line.clone())
        .unwrap_or_else(|| line_for_version(installed_version));
    let installed_channel = installed
        .map(|release| release.channel.as_str())
        .unwrap_or("stable");

    let line = app
        .lines
        .iter()
        .find(|line| {
            line.id == installed_line
                && line.channel == installed_channel
                && line.status != "eol"
                && line.maintained
        })
        .or_else(|| app.lines.iter().find(|line| line.recommended))
        .or_else(|| app.lines.iter().find(|line| line.version == app.version))?;
    if compare_versions(&line.version, installed_version) != std::cmp::Ordering::Greater {
        return None;
    }
    let kind = update_kind(installed_version, &line.version, &installed_line, &line.id);
    Some((line, kind))
}

/// Fetches every enabled source, compares it with the installed catalog and
/// returns the updates. Shared by the manual endpoint and the OS scheduler.
pub(crate) async fn compute_updates(
    state: &Arc<GatewayState>,
    user: rumahl_core::UserId,
    device: Option<&str>,
) -> Result<(Vec<Value>, Vec<String>), ()> {
    let apps = state.apps.clone().ok_or(())?;
    // No session: the provider exposes an account-scoped catalog for the
    // OS update scheduler and verifies the account itself.
    let installed = match tokio::task::spawn_blocking(move || apps.system_catalog(user)).await {
        Ok(Ok(catalog)) => catalog,
        Ok(Err(_)) | Err(_) => return Err(()),
    };
    let user_id = user.to_string();
    let sources = sources_for(state.state_dir.as_deref(), &user_id)?;
    // The fetch bridge only needs the user for certificate pinning; there is no
    // session in the background scheduler.
    let identity = ShellIdentity {
        user_id: user,
        session_id: rumahl_core::SessionId::new(),
    };
    let allow_http = allow_http_for(state, &identity, device).await;
    let mut updates: Vec<Value> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    for source in sources.iter().filter(|source| source.enabled) {
        let Some(target) = crate::store::source_url(&source.url, allow_http) else {
            failed.push(source.url.clone());
            continue;
        };
        let remote = crate::store::fetch_remote(
            state,
            &identity,
            &target,
            "application/json",
            MAX_INDEX_BYTES,
        )
        .await;
        let Ok(remote) = remote else {
            failed.push(source.url.clone());
            continue;
        };
        let Some(index) = parse_index(&remote.bytes) else {
            failed.push(source.url.clone());
            continue;
        };
        for app in index {
            let Some(installed_app) = installed.iter().find(|item| item.id == app.id) else {
                continue;
            };
            if installed_app.revoked {
                continue;
            }
            let Some((line, kind)) = update_target(&app, &installed_app.version) else {
                continue;
            };
            // Indexes may publish package URLs relative to the source.
            let Some(package_url) = url::Url::parse(&source.url)
                .ok()
                .and_then(|base| base.join(&line.package_url).ok())
                .map(|url| url.to_string())
                .filter(|url| crate::store::source_url(url, allow_http).is_some())
            else {
                continue;
            };
            updates.push(json!({
                "appId": app.id,
                "title": app.title,
                "sourceId": source.url,
                "sourceName": source.name,
                "version": line.version,
                "installedVersion": installed_app.version,
                "line": line.id,
                "lineLabel": if line.label.is_empty() { line.id.clone() } else { line.label.clone() },
                "channel": line.channel,
                "lineStatus": line.status,
                "updateKind": kind,
                "packageUrl": package_url,
                "runtime": installed_app.runtime,
            }));
        }
    }
    updates.sort_by(|left, right| {
        left.get("title")
            .and_then(Value::as_str)
            .cmp(&right.get("title").and_then(Value::as_str))
    });
    Ok((updates, failed))
}

async fn updates_check(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<DeviceQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let identity = match write_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if !body.is_empty() && body.as_ref() != b"{}" {
        return error(StatusCode::BAD_REQUEST);
    }
    crate::store_scheduler::remember(identity.user_id, query.device.as_deref());
    let result =
        crate::store_scheduler::run_now(&state, identity.user_id, query.device.as_deref()).await;
    match result {
        Ok(response) => json_response(response),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn updates_state(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let identity = match session_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    json_response(crate::store_scheduler::state(identity.user_id))
}

async fn policy_load(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let identity = match session_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    let user_id = identity.user_id.to_string();
    match policy_for(state.state_dir.as_deref(), &user_id) {
        Ok(policy) => json_response(json!({
            "updatePolicyVersion": 1,
            "all": policy.all,
            "apps": policy.apps,
        })),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PolicyRequest {
    all: bool,
    apps: std::collections::BTreeMap<String, bool>,
}

async fn policy_save(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let identity = match write_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    let Some(state_dir) = state.state_dir.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let Ok(request) = serde_json::from_slice::<PolicyRequest>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    if request.apps.len() > MAX_POLICY_APPS
        || request
            .apps
            .keys()
            .any(|id| id.is_empty() || id.len() > 255)
    {
        return error(StatusCode::BAD_REQUEST);
    }
    let policy = UpdatePolicy {
        all: request.all,
        apps: request.apps,
    };
    let user_id = identity.user_id.to_string();
    match store_policy(&state_dir, &user_id, policy) {
        Ok(policy) => {
            crate::store_scheduler::trigger(identity.user_id);
            json_response(json!({
                "updatePolicyVersion": 1,
                "all": policy.all,
                "apps": policy.apps,
            }))
        }
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(url: &str) -> SourceEntry {
        SourceEntry {
            url: url.to_owned(),
            name: "Example".to_owned(),
            kind: "website".to_owned(),
            enabled: true,
        }
    }

    #[test]
    fn versions_compare_numerically() {
        assert_eq!(
            compare_versions("1.2.0", "1.10.0"),
            std::cmp::Ordering::Less
        );
        assert_eq!(compare_versions("2.0", "2.0.0"), std::cmp::Ordering::Equal);
        assert_eq!(
            compare_versions("v1.3.0", "1.2.9"),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            compare_versions("1.0.0-beta.2", "1.0.0"),
            std::cmp::Ordering::Equal
        );
    }

    #[test]
    fn calendar_versions_use_the_month_as_line() {
        assert_eq!(line_for_version("2026.12.2"), "2026.12");
        assert_eq!(line_for_version("1.4.0"), "1");
        assert_eq!(line_for_version("v2.0.0"), "2");
    }

    #[test]
    fn update_kind_classifies_major_minor_patch() {
        assert_eq!(update_kind("1.2.3", "1.2.4", "1", "1"), "patch");
        assert_eq!(update_kind("1.2.3", "1.3.0", "1", "1"), "minor");
        assert_eq!(update_kind("1.2.3", "2.0.0", "1", "2"), "major");
        assert_eq!(
            update_kind("2026.11.3", "2026.12.0", "2026.11", "2026.12"),
            "major"
        );
    }

    #[test]
    fn parses_release_lines_and_version_history() {
        let index = br#"{
          "storeVersion": 1,
          "apps": [{
            "id": "app.example",
            "title": "Example",
            "version": "2.0.1",
            "packageUrl": "https://example.com/2.0.1.json",
            "versionHistory": [
              {"version": "2.0.1", "packageUrl": "https://example.com/2.0.1.json", "line": "2", "channel": "stable"},
              {"version": "1.9.4", "packageUrl": "https://example.com/1.9.4.json", "line": "1", "channel": "stable"}
            ],
            "releaseLines": [
              {"id": "2", "label": "2.x", "channel": "stable", "version": "2.0.1", "packageUrl": "https://example.com/2.0.1.json", "recommended": true},
              {"id": "1", "label": "1.x LTS", "channel": "stable", "version": "1.9.4", "packageUrl": "https://example.com/1.9.4.json", "status": "lts"}
            ]
          }]
        }"#;
        let parsed = parse_index(index).expect("index parses");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].releases.len(), 2);
        assert_eq!(parsed[0].lines.len(), 2);
        assert_eq!(parsed[0].lines[0].label, "2.x");
        assert!(parsed[0].lines[0].recommended);
        assert_eq!(parsed[0].lines[1].status, "lts");
    }

    #[test]
    fn follows_the_installed_line_and_escalates_only_for_majors() {
        let app = IndexApp {
            id: "app.example".to_owned(),
            title: "Example".to_owned(),
            version: "2.0.1".to_owned(),
            releases: vec![
                IndexRelease {
                    version: "2.0.1".to_owned(),
                    package_url: "https://example.com/2.0.1.json".to_owned(),
                    line: "2".to_owned(),
                    channel: "stable".to_owned(),
                },
                IndexRelease {
                    version: "1.9.4".to_owned(),
                    package_url: "https://example.com/1.9.4.json".to_owned(),
                    line: "1".to_owned(),
                    channel: "stable".to_owned(),
                },
                IndexRelease {
                    version: "0.9.0".to_owned(),
                    package_url: "https://example.com/0.9.0.json".to_owned(),
                    line: "0".to_owned(),
                    channel: "stable".to_owned(),
                },
            ],
            lines: vec![
                IndexLine {
                    id: "2".to_owned(),
                    label: "2.x".to_owned(),
                    channel: "stable".to_owned(),
                    version: "2.0.1".to_owned(),
                    package_url: "https://example.com/2.0.1.json".to_owned(),
                    status: "active".to_owned(),
                    maintained: true,
                    recommended: true,
                },
                IndexLine {
                    id: "1".to_owned(),
                    label: "1.x LTS".to_owned(),
                    channel: "stable".to_owned(),
                    version: "1.9.5".to_owned(),
                    package_url: "https://example.com/1.9.5.json".to_owned(),
                    status: "lts".to_owned(),
                    maintained: true,
                    recommended: false,
                },
                IndexLine {
                    id: "0".to_owned(),
                    label: "0.x".to_owned(),
                    channel: "stable".to_owned(),
                    version: "0.9.0".to_owned(),
                    package_url: "https://example.com/0.9.0.json".to_owned(),
                    status: "eol".to_owned(),
                    maintained: false,
                    recommended: false,
                },
            ],
        };
        let (line, kind) = update_target(&app, "1.9.4").expect("line update");
        assert_eq!(line.version, "1.9.5");
        assert_eq!(kind, "patch");
        let (line, kind) = update_target(&app, "0.9.0").expect("fallback to recommended");
        assert_eq!(line.version, "2.0.1");
        assert_eq!(kind, "major");
    }

    #[test]
    fn derives_a_line_for_an_index_without_release_lines() {
        let index = br#"{
          "storeVersion": 1,
          "apps": [{
            "id": "app.example",
            "title": "Example",
            "version": "1.2.3",
            "packageUrl": "https://example.com/1.2.3.json"
          }]
        }"#;
        let parsed = parse_index(index).expect("index parses");
        assert_eq!(parsed[0].lines.len(), 1);
        assert!(parsed[0].lines[0].recommended);
        assert_eq!(parsed[0].lines[0].version, "1.2.3");
    }

    #[test]
    fn sources_roundtrip_per_user() {
        let dir = std::env::temp_dir().join(format!(
            "rumahl-store-sources-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        assert!(
            store_sources(&dir, "user-a", vec![source("https://a.example/store.json")]).is_ok()
        );
        assert!(
            store_sources(&dir, "user-b", vec![source("https://b.example/store.json")]).is_ok()
        );
        let a = sources_for(Some(&dir), "user-a").unwrap();
        let b = sources_for(Some(&dir), "user-b").unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].url, "https://a.example/store.json");
        assert_eq!(b[0].url, "https://b.example/store.json");
        let missing = sources_for(Some(&dir), "user-c").unwrap();
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].url, OFFICIAL_STORE_URL);
        assert_eq!(missing[0].name, OFFICIAL_STORE_NAME);
        // Saving an explicit list replaces the default; an empty list stays empty.
        assert!(store_sources(&dir, "user-c", vec![]).is_ok());
        assert!(sources_for(Some(&dir), "user-c").unwrap().is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn duplicate_urls_are_collapsed() {
        let dir = std::env::temp_dir().join(format!(
            "rumahl-store-sources-dup-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let saved = store_sources(
            &dir,
            "user-a",
            vec![
                source("https://a.example/store.json"),
                source("https://a.example/store.json"),
            ],
        )
        .unwrap();
        assert_eq!(saved.len(), 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn sources_require_a_valid_https_url() {
        assert!(valid_source(
            &source("https://store.example/store.json"),
            false
        ));
        assert!(!valid_source(
            &source("http://store.example/store.json"),
            false
        ));
        assert!(valid_source(
            &source("http://localhost:3000/store.json"),
            true
        ));
        assert!(!valid_source(
            &source("ftp://store.example/store.json"),
            true
        ));
        assert!(!valid_source(
            &SourceEntry {
                kind: "unknown".to_owned(),
                ..source("https://store.example/store.json")
            },
            false
        ));
    }
}
