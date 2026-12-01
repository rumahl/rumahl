//! OS system updates from the fixed release repository.
//!
//! Releases come from `github.com/rumahl/rumahl`; there is no configurable
//! source. Stable releases can download automatically, beta releases are
//! opt-in, and development builds never offer updates. Applying an update
//! calls the image updater shipped by the release image and requires an
//! administrator.

use crate::server::{administrator, authenticate, credential, error, secure_headers, valid_origin};
use crate::{GatewayState, ShellIdentity};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Fixed release repository; never configurable.
const RELEASES_URL: &str = "https://api.github.com/repos/rumahl/rumahl/releases?per_page=30";
const REPOSITORY: &str = "https://github.com/rumahl/rumahl";
const SETTINGS_FILE: &str = "system-updates.json";
const DOWNLOAD_DIR: &str = "system-updates";
const SETTINGS_VERSION: u32 = 1;
const MAX_RELEASES_BYTES: usize = 2 * 1024 * 1024;
const MAX_ARTIFACT_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const STALE_AFTER: u64 = 60 * 60;
const FIRST_CHECK: Duration = Duration::from_secs(120);

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new()
        .route(
            "/api/v1/shell/system-updates",
            get(get_state)
                .put(save_settings)
                .layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/v1/shell/system-updates/check",
            post(check_now).layer(DefaultBodyLimit::max(2048)),
        )
        .route(
            "/api/v1/shell/system-updates/download",
            post(download_now).layer(DefaultBodyLimit::max(2048)),
        )
        .route(
            "/api/v1/shell/system-updates/install",
            post(install_now).layer(DefaultBodyLimit::max(2048)),
        )
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct UpdateSettings {
    format_version: u32,
    channel: String,
    auto_download: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            format_version: SETTINGS_VERSION,
            channel: "stable".to_owned(),
            auto_download: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReleaseAsset {
    name: String,
    browser_download_url: String,
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Clone)]
struct Available {
    version: String,
    channel: String,
    title: String,
    notes: String,
    asset: ReleaseAsset,
    page: String,
}

struct Download {
    version: String,
    path: PathBuf,
    bytes: u64,
    total: u64,
    ready: bool,
}

struct UpdateState {
    checked_at: u64,
    checking: bool,
    available: Option<Available>,
    download: Option<Download>,
    installing: bool,
    installed_version: Option<String>,
    error: Option<String>,
}

static STATE: LazyLock<Mutex<UpdateState>> = LazyLock::new(|| {
    Mutex::new(UpdateState {
        checked_at: 0,
        checking: false,
        available: None,
        download: None,
        installing: false,
        installed_version: None,
        error: None,
    })
});
static STARTED: OnceLock<()> = OnceLock::new();
static WRITE: Mutex<()> = Mutex::new(());

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Internal development builds never touch the update system.
pub(crate) fn disabled() -> Option<&'static str> {
    if cfg!(debug_assertions) {
        return Some("development");
    }
    if std::env::var("RUMAHL_OS_CHANNEL").is_ok_and(|channel| channel.eq_ignore_ascii_case("dev")) {
        return Some("development");
    }
    // A release image that does not ship the privileged image updater must not
    // offer an install button that can only fail.
    if updater_command().is_none() {
        return Some("unsupported");
    }
    None
}

pub(crate) fn installed_version() -> String {
    std::env::var("RUMAHL_OS_VERSION").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_owned())
}

fn settings_path(state_dir: &Path) -> PathBuf {
    state_dir.join(SETTINGS_FILE)
}

fn valid_channel(channel: &str) -> bool {
    matches!(channel, "stable" | "beta")
}

fn load_settings(state_dir: Option<&Path>) -> UpdateSettings {
    let Some(state_dir) = state_dir else {
        return UpdateSettings::default();
    };
    let Ok(bytes) = fs::read(settings_path(state_dir)) else {
        return UpdateSettings::default();
    };
    if bytes.len() as u64 > 64 * 1024 {
        return UpdateSettings::default();
    }
    let Ok(settings) = serde_json::from_slice::<UpdateSettings>(&bytes) else {
        return UpdateSettings::default();
    };
    if settings.format_version != SETTINGS_VERSION || !valid_channel(&settings.channel) {
        return UpdateSettings::default();
    }
    settings
}

fn save_settings_file(state_dir: &Path, settings: &UpdateSettings) -> Result<(), ()> {
    let _guard = WRITE.lock().map_err(|_| ())?;
    let bytes = serde_json::to_vec_pretty(settings).map_err(|_| ())?;
    let path = settings_path(state_dir);
    let temporary = path.with_file_name(format!(
        ".{SETTINGS_FILE}.{}-{}",
        std::process::id(),
        now_seconds()
    ));
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, &path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(|_| ())
}

fn version_parts(value: &str) -> Vec<u64> {
    let clean = value.trim().trim_start_matches(['v', 'V']);
    clean
        .split(['-', '+'])
        .next()
        .unwrap_or("")
        .split('.')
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

fn channel_of(release: &Release) -> &'static str {
    let tag = release.tag_name.to_ascii_lowercase();
    if release.prerelease || tag.contains("-beta") || tag.contains("-rc") {
        "beta"
    } else {
        "stable"
    }
}

/// A release asset the in-place updater can apply. The full disk image is a
/// reflash artifact and is not an update. Only the signed A/B bundle is.
fn is_update_artifact(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.starts_with("rumahl-update-") && name.ends_with(".tar.zst")
}

/// Picks the newest release in `channel` that is newer than `installed`.
fn pick_release<'a>(
    releases: &'a [Release],
    channel: &str,
    installed: &str,
) -> Option<&'a Release> {
    releases
        .iter()
        .filter(|release| !release.draft && channel_of(release) == channel)
        .filter(|release| compare_versions(&release.tag_name, installed).is_gt())
        .max_by(|left, right| compare_versions(&left.tag_name, &right.tag_name))
}

fn asset_for(release: &Release) -> Option<ReleaseAsset> {
    // No bundle means no in-place update. Never fall back to an image that the
    // helper cannot verify and would not boot safely.
    release
        .assets
        .iter()
        .find(|asset| is_update_artifact(&asset.name))
        .cloned()
}

fn release_page(release: &Release) -> String {
    format!("{REPOSITORY}/releases/tag/{}", release.tag_name)
}

fn available_from(release: &Release) -> Option<Available> {
    let asset = asset_for(release)?;
    Some(Available {
        version: release.tag_name.trim_start_matches(['v', 'V']).to_owned(),
        channel: channel_of(release).to_owned(),
        title: if release.name.trim().is_empty() {
            release.tag_name.clone()
        } else {
            release.name.clone()
        },
        notes: release.body.chars().take(4000).collect(),
        asset,
        page: release_page(release),
    })
}

/// Slot and rollback state comes from the privileged updater through the
/// host-config broker. A broker without the helper reports unsupported.
async fn system_status() -> Value {
    match tokio::task::spawn_blocking(|| {
        crate::host_config::request(&json!({"op": "system-update-status"}))
    })
    .await
    {
        Ok(Ok(value)) => value,
        _ => json!({ "ok": false, "error": "unsupported" }),
    }
}

async fn response_json(settings: &UpdateSettings) -> Value {
    let mut value = state_json(settings);
    if let Some(object) = value.as_object_mut() {
        object.insert("system".to_owned(), system_status().await);
    }
    value
}

fn state_json(settings: &UpdateSettings) -> Value {
    let Ok(state) = STATE.lock() else {
        return json!({ "systemUpdateVersion": 1 });
    };
    let installed = installed_version();
    json!({
        "systemUpdateVersion": 1,
        "disabled": disabled(),
        "repository": REPOSITORY,
        "installedVersion": state.installed_version.clone().unwrap_or(installed),
        "channel": settings.channel,
        "autoDownload": settings.auto_download,
        "checking": state.checking,
        "checkedAt": state.checked_at,
        "error": state.error,
        "installing": state.installing,
        "update": state.available.as_ref().map(|available| json!({
            "version": available.version,
            "channel": available.channel,
            "title": available.title,
            "notes": available.notes,
            "page": available.page,
            "url": available.asset.browser_download_url,
            "size": available.asset.size,
        })),
        "download": state.download.as_ref().map(|download| json!({
            "version": download.version,
            "bytes": download.bytes,
            "total": download.total,
            "ready": download.ready,
        })),
    })
}

/// The updater runs as root in the release image; debug/dev builds are disabled.
fn updater_command() -> Option<PathBuf> {
    let path = std::env::var("RUMAHL_SYSTEM_UPDATE_HELPER")
        .unwrap_or_else(|_| "/usr/lib/rumahl/system-update".to_owned());
    let path = PathBuf::from(path);
    path.is_file().then_some(path)
}

fn update_client() -> Option<reqwest::Client> {
    // Fixed, first-party origin: no user-supplied URL can reach this client.
    reqwest::Client::builder()
        .user_agent(format!("rumahl-os/{}", installed_version()))
        .timeout(Duration::from_secs(30))
        .build()
        .ok()
}

async fn fetch_releases() -> Result<Vec<Release>, String> {
    let client = update_client().ok_or_else(|| "unavailable".to_owned())?;
    let response = client
        .get(RELEASES_URL)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|_| "unavailable".to_owned())?;
    if !response.status().is_success() {
        return Err("unavailable".to_owned());
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|_| "unavailable".to_owned())?;
    if bytes.len() > MAX_RELEASES_BYTES {
        return Err("unavailable".to_owned());
    }
    serde_json::from_slice(&bytes).map_err(|_| "invalid-release".to_owned())
}

async fn run_check(state: Arc<GatewayState>, channel: String) {
    {
        let Ok(mut current) = STATE.lock() else {
            return;
        };
        if current.checking {
            return;
        }
        current.checking = true;
    }
    let result = fetch_releases().await;
    let installed = installed_version();
    let settings = load_settings(state.state_dir.as_deref());
    let mut download_start = false;
    {
        let Ok(mut current) = STATE.lock() else {
            return;
        };
        current.checking = false;
        current.checked_at = now_seconds();
        match result {
            Ok(releases) => {
                current.available =
                    pick_release(&releases, &channel, &installed).and_then(available_from);
                current.error = None;
                let stable = current
                    .available
                    .as_ref()
                    .is_some_and(|available| available.channel == "stable");
                let downloaded = current.download.as_ref().is_some_and(|download| {
                    current
                        .available
                        .as_ref()
                        .is_some_and(|available| download.version == available.version)
                });
                download_start = settings.auto_download && stable && !downloaded;
            }
            Err(code) => {
                current.error = Some(code);
            }
        }
    }
    if download_start {
        spawn_download(state.clone());
    }
}

fn spawn_download(state: Arc<GatewayState>) {
    let Some(state_dir) = state.state_dir.clone() else {
        return;
    };
    {
        let Ok(mut current) = STATE.lock() else {
            return;
        };
        if current
            .download
            .as_ref()
            .is_some_and(|download| !download.ready)
        {
            return;
        }
        let Some(available) = current.available.clone() else {
            return;
        };
        current.download = Some(Download {
            version: available.version.clone(),
            path: PathBuf::new(),
            bytes: 0,
            total: available.asset.size,
            ready: false,
        });
    }
    tokio::spawn(async move {
        let result = download_artifact(&state_dir).await;
        let Ok(mut current) = STATE.lock() else {
            return;
        };
        match result {
            Ok((path, bytes)) => {
                if let Some(download) = current.download.as_mut() {
                    download.path = path;
                    download.bytes = bytes;
                    download.total = bytes.max(download.total);
                    download.ready = true;
                }
            }
            Err(code) => {
                current.download = None;
                current.error = Some(code);
            }
        }
    });
}

async fn download_artifact(state_dir: &Path) -> Result<(PathBuf, u64), String> {
    let available = {
        let Ok(current) = STATE.lock() else {
            return Err("unavailable".to_owned());
        };
        current
            .available
            .clone()
            .ok_or_else(|| "unavailable".to_owned())?
    };
    let directory = state_dir.join(DOWNLOAD_DIR);
    fs::create_dir_all(&directory).map_err(|_| "unavailable".to_owned())?;
    let file_name = available
        .asset
        .name
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty() && !name.contains(".."))
        .ok_or_else(|| "invalid-asset".to_owned())?;
    let target = directory.join(format!("{}-{file_name}", available.version));
    let client = update_client().ok_or_else(|| "unavailable".to_owned())?;
    let response = client
        .get(&available.asset.browser_download_url)
        .send()
        .await
        .map_err(|_| "unavailable".to_owned())?;
    if !response.status().is_success() {
        return Err("unavailable".to_owned());
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_ARTIFACT_BYTES)
    {
        return Err("too-large".to_owned());
    }
    let mut file = fs::File::create(&target).map_err(|_| "unavailable".to_owned())?;
    let mut hasher = Sha256::new();
    let mut bytes: u64 = 0;
    let mut response = response;
    loop {
        let chunk = response
            .chunk()
            .await
            .map_err(|_| "unavailable".to_owned())?;
        let Some(chunk) = chunk else {
            break;
        };
        bytes += chunk.len() as u64;
        if bytes > MAX_ARTIFACT_BYTES {
            drop(file);
            let _ = fs::remove_file(&target);
            return Err("too-large".to_owned());
        }
        hasher.update(&chunk);
        file.write_all(&chunk)
            .map_err(|_| "unavailable".to_owned())?;
        if let Ok(mut current) = STATE.lock()
            && let Some(download) = current.download.as_mut()
        {
            download.bytes = bytes;
        }
    }
    file.sync_all().map_err(|_| "unavailable".to_owned())?;
    drop(file);
    if let Some(digest) = available.asset.digest.as_deref() {
        let expected = digest
            .trim()
            .trim_start_matches("sha256:")
            .to_ascii_lowercase();
        let actual = hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        if !expected.is_empty() && expected != actual {
            let _ = fs::remove_file(&target);
            return Err("checksum".to_owned());
        }
    }
    Ok((target, bytes))
}

async fn session_identity(
    state: &Arc<GatewayState>,
    headers: &HeaderMap,
) -> Result<ShellIdentity, Response> {
    let token = credential(headers).map_err(|_| error(StatusCode::UNAUTHORIZED))?;
    authenticate(state, &token)
        .await
        .map_err(|_| error(StatusCode::UNAUTHORIZED))
}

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

fn json_response(value: Value) -> Response {
    let mut response = axum::Json(value).into_response();
    secure_headers(&mut response);
    response
}

async fn get_state(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let _identity = match session_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    let settings = load_settings(state.state_dir.as_deref());
    if disabled().is_none() {
        let stale = STATE
            .lock()
            .map(|current| {
                current.checked_at == 0 || now_seconds() - current.checked_at > STALE_AFTER
            })
            .unwrap_or(false);
        if stale {
            tokio::spawn(run_check(state.clone(), settings.channel.clone()));
        }
    }
    json_response(response_json(&settings).await)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SettingsRequest {
    channel: String,
    auto_download: bool,
}

async fn save_settings(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let _identity = match write_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if disabled().is_some() {
        return error(StatusCode::NOT_IMPLEMENTED);
    }
    let Some(state_dir) = state.state_dir.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let Ok(request) = serde_json::from_slice::<SettingsRequest>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    if !valid_channel(&request.channel) {
        return error(StatusCode::BAD_REQUEST);
    }
    let settings = UpdateSettings {
        format_version: SETTINGS_VERSION,
        channel: request.channel,
        auto_download: request.auto_download,
    };
    if save_settings_file(&state_dir, &settings).is_err() {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    }
    tokio::spawn(run_check(state.clone(), settings.channel.clone()));
    json_response(response_json(&settings).await)
}

async fn check_now(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let _identity = match write_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if disabled().is_some() {
        return error(StatusCode::NOT_IMPLEMENTED);
    }
    let settings = load_settings(state.state_dir.as_deref());
    tokio::spawn(run_check(state.clone(), settings.channel.clone()));
    json_response(response_json(&settings).await)
}

async fn download_now(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let _identity = match write_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if disabled().is_some() {
        return error(StatusCode::NOT_IMPLEMENTED);
    }
    spawn_download(state.clone());
    let settings = load_settings(state.state_dir.as_deref());
    json_response(response_json(&settings).await)
}

async fn install_now(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let identity = match write_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if disabled().is_some() {
        return error(StatusCode::NOT_IMPLEMENTED);
    }
    // Installing a system image requires administrator rights.
    if !administrator(&state, identity.user_id).await {
        return error(StatusCode::FORBIDDEN);
    }
    if updater_command().is_none() {
        return error(StatusCode::NOT_IMPLEMENTED);
    }
    // The helper must be able to see A/B slots and its GRUB environment
    // block. An image without them reports unsupported and installs nothing.
    if system_status().await.get("ok").and_then(Value::as_bool) != Some(true) {
        return error(StatusCode::NOT_IMPLEMENTED);
    }
    let (path, version) = {
        let Ok(mut current) = STATE.lock() else {
            return error(StatusCode::SERVICE_UNAVAILABLE);
        };
        if current.installing {
            return error(StatusCode::CONFLICT);
        }
        let Some((path, version, ready)) = current.download.as_ref().map(|download| {
            (
                download.path.clone(),
                download.version.clone(),
                download.ready,
            )
        }) else {
            return error(StatusCode::CONFLICT);
        };
        if !ready {
            return error(StatusCode::CONFLICT);
        }
        current.installing = true;
        (path, version)
    };
    let artifact = path.clone();
    // Applying an image is privileged: the platform asks the root host-config
    // broker, which validates the artifact path and runs the helper.
    let result = tokio::task::spawn_blocking(move || {
        crate::host_config::request(&json!({
            "op": "system-update-apply",
            "artifact": artifact,
        }))
    })
    .await;
    if let Ok(mut current) = STATE.lock() {
        current.installing = false;
        match result {
            Ok(Ok(value)) if value.get("ok").and_then(Value::as_bool) == Some(true) => {
                current.installed_version = Some(version);
                current.error = None;
            }
            Ok(Ok(value)) => {
                current.error = Some(
                    value
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("install-failed")
                        .to_owned(),
                );
            }
            _ => current.error = Some("unavailable".to_owned()),
        }
    }
    json_response(response_json(&load_settings(state.state_dir.as_deref())).await)
}

/// Background check for automatic stable downloads.
pub(crate) fn start(state: Arc<GatewayState>) {
    if disabled().is_some() || STARTED.set(()).is_err() {
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    handle.spawn(async move {
        tokio::time::sleep(FIRST_CHECK).await;
        loop {
            let settings = load_settings(state.state_dir.as_deref());
            run_check(state.clone(), settings.channel.clone()).await;
            tokio::time::sleep(CHECK_INTERVAL).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, prerelease: bool) -> Release {
        Release {
            tag_name: tag.to_owned(),
            name: String::new(),
            body: String::new(),
            draft: false,
            prerelease,
            assets: vec![ReleaseAsset {
                name: format!("rumahl-os-{tag}.img"),
                browser_download_url: "https://github.com/rumahl/rumahl/asset.img".to_owned(),
                size: 1,
                digest: None,
            }],
        }
    }

    #[test]
    fn channels_split_stable_and_beta() {
        assert_eq!(channel_of(&release("v1.0.0", false)), "stable");
        assert_eq!(channel_of(&release("v1.1.0-beta.1", true)), "beta");
        assert_eq!(channel_of(&release("v1.2.0-rc1", false)), "beta");
    }

    #[test]
    fn picks_the_newest_newer_release_in_the_channel() {
        let releases = vec![
            release("v1.0.0", false),
            release("v1.2.0", false),
            release("v1.3.0", true),
            release("v1.1.0", false),
        ];
        assert_eq!(
            pick_release(&releases, "stable", "1.0.0").map(|r| r.tag_name.clone()),
            Some("v1.2.0".to_owned())
        );
        assert_eq!(
            pick_release(&releases, "beta", "1.2.0").map(|r| r.tag_name.clone()),
            Some("v1.3.0".to_owned())
        );
        assert!(pick_release(&releases, "stable", "1.2.0").is_none());
    }

    #[test]
    fn only_signed_ab_bundles_are_in_place_updates() {
        assert!(is_update_artifact("rumahl-update-1.2.0.tar.zst"));
        assert!(!is_update_artifact("rumahl-os-1.2.0-x86_64.img.zst"));
        assert!(!is_update_artifact("rumahl-update-1.2.0.tar"));
        assert!(!is_update_artifact("SHA256SUMS"));
        assert!(!is_update_artifact("rumahl-shell-1.2.0.tar.zst"));
    }

    #[test]
    fn a_release_without_a_bundle_offers_no_update() {
        let mut release = release("v1.4.0", false);
        release.assets = vec![ReleaseAsset {
            name: "rumahl-os-1.4.0-x86_64.img.zst".to_owned(),
            browser_download_url: "https://github.com/rumahl/rumahl/asset.img.zst".to_owned(),
            size: 1,
            digest: None,
        }];
        assert!(asset_for(&release).is_none());
        release.assets.push(ReleaseAsset {
            name: "rumahl-update-1.4.0.tar.zst".to_owned(),
            browser_download_url: "https://github.com/rumahl/rumahl/update.tar.zst".to_owned(),
            size: 2,
            digest: None,
        });
        assert_eq!(asset_for(&release).unwrap().size, 2);
    }

    #[test]
    fn versions_compare_numerically() {
        assert!(compare_versions("1.10.0", "1.9.0").is_gt());
        assert!(compare_versions("v1.2", "1.2.0").is_eq());
        assert!(compare_versions("1.0.0-beta.1", "1.0.0").is_eq());
    }

    #[test]
    fn development_builds_disable_updates() {
        // Tests run as debug builds; the update system must stay off.
        assert_eq!(disabled(), Some("development"));
    }
}
