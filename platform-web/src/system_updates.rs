//! OS system updates from the fixed release repository.
//!
//! Releases come from `github.com/rumahl/rumahl`; there is no configurable
//! source. Stable releases can download automatically, beta releases are
//! opt-in, and development builds never offer updates. Applying an update
//! calls the image updater shipped by the release image and requires an
//! administrator.

use crate::server::{administrator, authenticate, credential, error, secure_headers};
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
    net::IpAddr,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use url::{Host, Url};

/// Fixed release repository; never configurable.
const RELEASES_URL: &str = "https://api.github.com/repos/rumahl/rumahl/releases?per_page=30";
const REPOSITORY: &str = "https://github.com/rumahl/rumahl";
/// Build-time baked development update source. Read-only; never settable from
/// the UI or environment and only accepted for private IP literals.
const UPDATE_SERVER_FILE: &str = "/etc/rumahl/update-server";
const SETTINGS_FILE: &str = "system-updates.json";
const CHAIN_FILE: &str = "system-updates-chain.json";
const CHAIN_VERSION: u32 = 1;
const DOWNLOAD_DIR: &str = "system-updates";
const SETTINGS_VERSION: u32 = 1;
const MAX_RELEASES_BYTES: usize = 2 * 1024 * 1024;
const MAX_ARTIFACT_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const STALE_AFTER: u64 = 60 * 60;
const FIRST_CHECK: Duration = Duration::from_secs(120);
const CHAIN_START_DELAY: Duration = Duration::from_secs(20);
const CHAIN_INTERVAL: Duration = Duration::from_secs(15);
const UPDATE_SPACE_RESERVE: u64 = 512 * 1024 * 1024;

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
            "/api/v1/shell/system-updates/discard",
            post(discard_now).layer(DefaultBodyLimit::max(2048)),
        )
        .route(
            "/api/v1/shell/system-updates/install",
            post(install_now).layer(DefaultBodyLimit::max(2048)),
        )
        .route(
            "/api/v1/shell/system-updates/select",
            post(select_now).layer(DefaultBodyLimit::max(2048)),
        )
        .route(
            "/api/v1/shell/system-updates/rollback",
            post(rollback_now).layer(DefaultBodyLimit::max(2048)),
        )
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct UpdateSettings {
    format_version: u32,
    channel: String,
    auto_download: bool,
    #[serde(default = "default_sequential")]
    sequential: bool,
}

fn default_sequential() -> bool {
    true
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            format_version: SETTINGS_VERSION,
            channel: "stable".to_owned(),
            auto_download: false,
            sequential: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct UpdateChain {
    format_version: u32,
    target: String,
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
    /// `patch` (same major/minor), `minor` (same major) or `major`.
    kind: String,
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
    finalizing: bool,
}

struct UpdateState {
    checked_at: u64,
    checking: bool,
    available: Vec<Available>,
    selected_version: Option<String>,
    download: Option<Download>,
    installing: bool,
    installed_version: Option<String>,
    error: Option<String>,
    error_detail: Option<String>,
    chain_target: Option<String>,
}

impl UpdateState {
    fn selected(&self) -> Option<&Available> {
        let selected = self.selected_version.as_deref()?;
        self.available
            .iter()
            .find(|available| available.version == selected)
    }

    fn set_selected(&mut self, version: &str) -> bool {
        if self
            .available
            .iter()
            .any(|available| available.version == version)
        {
            self.selected_version = Some(version.to_owned());
            true
        } else {
            false
        }
    }
}

static STATE: LazyLock<Mutex<UpdateState>> = LazyLock::new(|| {
    Mutex::new(UpdateState {
        checked_at: 0,
        checking: false,
        available: Vec::new(),
        selected_version: None,
        download: None,
        installing: false,
        installed_version: None,
        error: None,
        error_detail: None,
        chain_target: None,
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

fn is_private_update_ip(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => {
            let octets = ip.octets();
            ip.is_loopback()
                || ip.is_link_local()
                || octets[0] == 10
                || (octets[0] == 172 && (16..=31).contains(&octets[1]))
                || (octets[0] == 192 && octets[1] == 168)
        }
        IpAddr::V6(ip) => {
            let segments = ip.segments();
            ip.is_loopback() || (segments[0] & 0xfe00) == 0xfc00 || (segments[0] & 0xffc0) == 0xfe80
        }
    }
}

/// Validates and normalizes a built-in development update server URL. Only a
/// private IP literal is allowed: hostnames, public addresses, credentials,
/// paths, queries and fragments are rejected.
fn normalize_update_server_url(raw: &str) -> Option<String> {
    let value = raw.trim();
    if value.is_empty() || value.len() > 512 {
        return None;
    }
    let url = Url::parse(value).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !matches!(url.path(), "" | "/")
    {
        return None;
    }
    let address = match url.host()? {
        Host::Ipv4(ip) => IpAddr::V4(ip),
        Host::Ipv6(ip) => IpAddr::V6(ip),
        Host::Domain(_) => return None,
    };
    if !is_private_update_ip(address) {
        return None;
    }
    let host = match address {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => format!("[{ip}]"),
    };
    let port = url
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    Some(format!("{}://{host}{port}", url.scheme()))
}

/// Returns the baked development update server, if the image was built with
/// one. This is the only place a non-GitHub update source can come from.
fn dev_update_server() -> Option<&'static str> {
    static SERVER: OnceLock<Option<String>> = OnceLock::new();
    SERVER
        .get_or_init(|| {
            fs::read_to_string(UPDATE_SERVER_FILE)
                .ok()
                .and_then(|raw| normalize_update_server_url(&raw))
        })
        .as_deref()
}

/// Resolves a release asset URL against the baked development server and
/// requires it to stay on that same private origin.
fn dev_asset_url(server: &str, raw: &str) -> Option<String> {
    let base = Url::parse(server).ok()?;
    let joined = base.join(raw.trim()).ok()?;
    if !matches!(joined.scheme(), "http" | "https")
        || !joined.username().is_empty()
        || joined.password().is_some()
        || joined.query().is_some()
        || joined.fragment().is_some()
    {
        return None;
    }
    let address = match joined.host()? {
        Host::Ipv4(ip) => IpAddr::V4(ip),
        Host::Ipv6(ip) => IpAddr::V6(ip),
        Host::Domain(_) => return None,
    };
    if !is_private_update_ip(address)
        || joined.scheme() != base.scheme()
        || joined.host() != base.host()
        || joined.port_or_known_default() != base.port_or_known_default()
    {
        return None;
    }
    Some(joined.into())
}

/// Internal development builds without a baked update server, and release
/// images without the privileged updater, never touch the update system. A
/// development image built with `--update-server` may install updates from
/// that private server even though its channel is `dev`.
pub(crate) fn disabled() -> Option<&'static str> {
    if dev_update_server().is_none() {
        if cfg!(debug_assertions) {
            return Some("development");
        }
        if std::env::var("RUMAHL_OS_CHANNEL")
            .is_ok_and(|channel| channel.eq_ignore_ascii_case("dev"))
        {
            return Some("development");
        }
        if let Ok(channel) = std::fs::read_to_string("/etc/rumahl/os-channel")
            && channel.trim().eq_ignore_ascii_case("dev")
        {
            return Some("development");
        }
    }
    // An image that does not ship the privileged image updater must not offer
    // an install button that can only fail.
    if updater_command().is_none() {
        return Some("unsupported");
    }
    None
}

pub(crate) fn installed_version() -> String {
    if let Ok(version) = std::env::var("RUMAHL_OS_VERSION") {
        let version = version.trim();
        if !version.is_empty() {
            return version.to_owned();
        }
    }
    if let Ok(version) = std::fs::read_to_string("/etc/rumahl/os-version") {
        let version = version.trim();
        if !version.is_empty() {
            return version.to_owned();
        }
    }
    env!("CARGO_PKG_VERSION").to_owned()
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

fn valid_version_value(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty()
        && value.len() <= 64
        && value.chars().all(|character| character.is_ascii_graphic())
}

fn normalize_chain_target(value: &str) -> Option<String> {
    let value = value.trim().trim_start_matches(['v', 'V']);
    valid_version_value(value).then(|| value.to_owned())
}

fn chain_path(state_dir: &Path) -> PathBuf {
    state_dir.join(CHAIN_FILE)
}

fn read_chain_target(state_dir: &Path) -> Option<String> {
    let bytes = fs::read(chain_path(state_dir)).ok()?;
    if bytes.len() > 4096 {
        return None;
    }
    let chain: UpdateChain = serde_json::from_slice(&bytes).ok()?;
    if chain.format_version != CHAIN_VERSION {
        return None;
    }
    normalize_chain_target(&chain.target)
}

fn write_chain_target(state_dir: &Path, target: &str) -> Result<(), ()> {
    let target = normalize_chain_target(target).ok_or(())?;
    fs::create_dir_all(state_dir).map_err(|_| ())?;
    let chain = UpdateChain {
        format_version: CHAIN_VERSION,
        target,
    };
    let body = serde_json::to_vec_pretty(&chain).map_err(|_| ())?;
    let path = chain_path(state_dir);
    let temporary = path.with_file_name(format!(
        ".{CHAIN_FILE}.{}-{}",
        std::process::id(),
        now_seconds()
    ));
    let result = (|| -> std::io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(&body)?;
        file.sync_all()?;
        fs::rename(&temporary, &path)?;
        if let Ok(directory) = fs::File::open(state_dir) {
            let _ = directory.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(|_| ())
}

fn clear_chain_target(state_dir: &Path) {
    let _ = fs::remove_file(chain_path(state_dir));
}

/// Picks the lowest newer release on the selected channel up to `target`.
/// Installing releases in ascending order lets an old device walk through
/// every required intermediate update, schema migration and reboot safely.
fn next_chain_release<'a>(
    releases: &'a [Release],
    channel: &str,
    installed: &str,
    target: &str,
) -> Option<&'a Release> {
    let mut candidates: Vec<&Release> = releases
        .iter()
        .filter(|release| !release.draft && channel_of(release) == channel)
        .filter(|release| asset_for(release).is_some())
        .filter(|release| compare_versions(&release.tag_name, installed).is_gt())
        .filter(|release| {
            compare_versions(&release.tag_name, target) != std::cmp::Ordering::Greater
        })
        .collect();
    candidates.sort_by(|left, right| compare_versions(&left.tag_name, &right.tag_name));
    candidates.into_iter().next()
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

fn parse_version(value: &str) -> Option<(u64, u64, u64)> {
    let clean = value.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Classifies an available update relative to the installed release. A new
/// major release is never merged with patches on the current version: both
/// remain selectable.
fn classify_update(installed: &str, candidate: &str) -> &'static str {
    let Some((current_major, current_minor, _)) = parse_version(installed) else {
        return "patch";
    };
    let Some((candidate_major, candidate_minor, _)) = parse_version(candidate) else {
        return "patch";
    };
    if candidate_major > current_major {
        "major"
    } else if candidate_minor > current_minor {
        "minor"
    } else {
        "patch"
    }
}

/// Picks the releases offered for `channel`: the newest patch on the current
/// minor line, the newest release on the current major line, and the newest
/// overall release. That keeps current-version patches available even after a
/// new major release appears, so the administrator can choose.
fn pick_releases<'a>(releases: &'a [Release], channel: &str, installed: &str) -> Vec<&'a Release> {
    let mut newer: Vec<&Release> = releases
        .iter()
        .filter(|release| !release.draft && channel_of(release) == channel)
        .filter(|release| compare_versions(&release.tag_name, installed).is_gt())
        .filter(|release| asset_for(release).is_some())
        .collect();
    newer.sort_by(|left, right| compare_versions(&right.tag_name, &left.tag_name));
    let Some((installed_major, installed_minor, _)) = parse_version(installed) else {
        return newer.into_iter().take(1).collect();
    };
    let mut picked: Vec<&Release> = Vec::new();
    let mut push = |release: &'a Release| {
        if !picked
            .iter()
            .any(|existing| existing.tag_name == release.tag_name)
        {
            picked.push(release);
        }
    };
    if let Some(same_minor) = newer.iter().copied().find(|release| {
        parse_version(&release.tag_name)
            .is_some_and(|(major, minor, _)| major == installed_major && minor == installed_minor)
    }) {
        push(same_minor);
    }
    if let Some(same_major) = newer.iter().copied().find(|release| {
        parse_version(&release.tag_name).is_some_and(|(major, _, _)| major == installed_major)
    }) {
        push(same_major);
    }
    if let Some(latest) = newer.first().copied() {
        push(latest);
    }
    picked.sort_by(|left, right| compare_versions(&left.tag_name, &right.tag_name).reverse());
    picked
}

/// The recommended choice prefers the current major line; a major jump is
/// offered but must be selected explicitly instead of silently replacing a
/// patched current release.
fn recommended_version(available: &[Available]) -> Option<String> {
    available
        .iter()
        .find(|update| update.kind == "patch")
        .or_else(|| available.iter().find(|update| update.kind != "major"))
        .or_else(|| available.first())
        .map(|update| update.version.clone())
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

fn available_from(release: &Release, installed: &str) -> Option<Available> {
    let asset = asset_for(release)?;
    let version = release.tag_name.trim_start_matches(['v', 'V']).to_owned();
    let kind = classify_update(installed, &version).to_owned();
    Some(Available {
        version,
        channel: channel_of(release).to_owned(),
        kind,
        title: if release.name.trim().is_empty() {
            release.tag_name.clone()
        } else {
            release.name.clone()
        },
        notes: release.body.chars().take(16000).collect(),
        asset,
        page: match dev_update_server() {
            Some(server) => format!("{server}/"),
            None => release_page(release),
        },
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

fn available_json(available: &Available) -> Value {
    json!({
        "version": available.version,
        "channel": available.channel,
        "kind": available.kind,
        "title": available.title,
        "notes": available.notes,
        "page": available.page,
        "url": available.asset.browser_download_url,
        "size": available.asset.size,
    })
}

fn state_json(settings: &UpdateSettings) -> Value {
    let Ok(state) = STATE.lock() else {
        return json!({ "systemUpdateVersion": 1 });
    };
    let installed = installed_version();
    json!({
        "systemUpdateVersion": 1,
        "disabled": disabled(),
        "repository": dev_update_server().unwrap_or(REPOSITORY),
        "installedVersion": state.installed_version.clone().unwrap_or(installed),
        "channel": settings.channel,
        "autoDownload": settings.auto_download,
        "sequential": settings.sequential,
        "chainTarget": state.chain_target,
        "checking": state.checking,
        "checkedAt": state.checked_at,
        "error": state.error,
        "errorDetail": state.error_detail,
        "installing": state.installing,
        "selectedVersion": state.selected_version,
        "update": state.selected().map(available_json),
        "updates": state.available.iter().map(available_json).collect::<Vec<_>>(),
        "download": state.download.as_ref().map(|download| json!({
            "version": download.version,
            "bytes": download.bytes,
            "total": download.total,
            "ready": download.ready,
            "finalizing": download.finalizing,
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

async fn fetch_releases_from_url(
    client: &reqwest::Client,
    url: &str,
) -> Result<Vec<Release>, String> {
    let response = client
        .get(url)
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

async fn fetch_releases() -> Result<Vec<Release>, String> {
    let client = update_client().ok_or_else(|| "unavailable".to_owned())?;
    if let Some(server) = dev_update_server() {
        let mut releases =
            fetch_releases_from_url(&client, &format!("{server}/releases.json")).await?;
        for release in &mut releases {
            for asset in &mut release.assets {
                asset.browser_download_url = dev_asset_url(server, &asset.browser_download_url)
                    .ok_or_else(|| "invalid-release".to_owned())?;
            }
        }
        return Ok(releases);
    }
    fetch_releases_from_url(&client, RELEASES_URL).await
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
                let available: Vec<Available> = pick_releases(&releases, &channel, &installed)
                    .into_iter()
                    .filter_map(|release| available_from(release, &installed))
                    .collect();
                let previous = current.selected_version.clone();
                current.available = available;
                let selected = previous
                    .filter(|version| {
                        current
                            .available
                            .iter()
                            .any(|available| &available.version == version)
                    })
                    .or_else(|| recommended_version(&current.available));
                current.selected_version = selected;
                current.error = None;
                current.error_detail = None;
                let auto = current
                    .selected()
                    .filter(|available| available.channel == "stable" && available.kind != "major")
                    .cloned();
                let downloaded = current.download.as_ref().is_some_and(|download| {
                    current
                        .selected()
                        .is_some_and(|available| download.version == available.version)
                });
                download_start = settings.auto_download
                    && auto.is_some()
                    && !downloaded
                    && current.chain_target.is_none();
            }
            Err(code) => {
                current.error = Some(code);
                current.error_detail = None;
            }
        }
    }
    if download_start {
        spawn_download(state.clone(), None);
    }
}

fn spawn_download(state: Arc<GatewayState>, version: Option<String>) {
    let Some(state_dir) = state.state_dir.clone() else {
        return;
    };
    let available = {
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
        if let Some(version) = version.as_deref()
            && !current.set_selected(version)
        {
            return;
        }
        let Some(available) = current.selected().cloned() else {
            return;
        };
        current.download = Some(Download {
            version: available.version.clone(),
            path: PathBuf::new(),
            bytes: 0,
            total: available.asset.size,
            ready: false,
            finalizing: false,
        });
        available
    };
    tokio::spawn(async move {
        let version = available.version.clone();
        let result = download_artifact(&state_dir, &available).await;
        let Ok(mut current) = STATE.lock() else {
            return;
        };
        let still_selected = current
            .download
            .as_ref()
            .is_some_and(|download| !download.ready && download.version == version);
        if !still_selected {
            return;
        }
        match result {
            Ok((path, bytes)) => {
                if let Some(download) = current.download.as_mut() {
                    download.path = path;
                    download.bytes = bytes;
                    download.total = bytes;
                    download.finalizing = false;
                    download.ready = true;
                }
            }
            Err(code) => {
                current.download = None;
                current.error = Some(code);
                current.error_detail = None;
            }
        }
    });
}

async fn download_artifact(
    state_dir: &Path,
    available: &Available,
) -> Result<(PathBuf, u64), String> {
    if let Some(free) = crate::available_bytes(state_dir)
        && free < available.asset.size.saturating_add(UPDATE_SPACE_RESERVE)
    {
        return Err("storage-full".to_owned());
    }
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
    let download_url = match dev_update_server() {
        Some(server) => dev_asset_url(server, &available.asset.browser_download_url)
            .ok_or_else(|| "invalid-asset".to_owned())?,
        None => available.asset.browser_download_url.clone(),
    };
    let client = update_client().ok_or_else(|| "unavailable".to_owned())?;
    let response = client
        .get(&download_url)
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
    if let Some(total) = response.content_length()
        && let Ok(mut current) = STATE.lock()
        && let Some(download) = current.download.as_mut()
        && download.version == available.version
    {
        download.total = total;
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
        file.write_all(&chunk).map_err(|error| {
            if error.kind() == std::io::ErrorKind::StorageFull || error.raw_os_error() == Some(28) {
                "storage-full".to_owned()
            } else {
                "unavailable".to_owned()
            }
        })?;
        if let Ok(mut current) = STATE.lock()
            && let Some(download) = current.download.as_mut()
        {
            download.bytes = bytes;
        }
    }
    if let Ok(mut current) = STATE.lock()
        && let Some(download) = current.download.as_mut()
        && download.version == available.version
    {
        download.total = bytes;
        download.finalizing = true;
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
    if !state.config.accepts_origin(headers) {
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
    #[serde(default = "default_sequential")]
    sequential: bool,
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
    let previous = load_settings(Some(&state_dir));
    let settings = UpdateSettings {
        format_version: SETTINGS_VERSION,
        channel: request.channel,
        auto_download: request.auto_download,
        sequential: request.sequential,
    };
    if save_settings_file(&state_dir, &settings).is_err() {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    }
    if !settings.sequential || settings.channel != previous.channel {
        clear_chain_target(&state_dir);
        if let Ok(mut current) = STATE.lock() {
            current.chain_target = None;
        }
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

/// Parses an optional `{"version":"..."}` request body. An empty body or `{}`
/// keeps the currently selected release.
fn requested_version(body: &[u8]) -> Result<Option<String>, ()> {
    let trimmed = std::str::from_utf8(body).map_err(|_| ())?.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        return Ok(None);
    }
    let value: Value = serde_json::from_str(trimmed).map_err(|_| ())?;
    let object = value.as_object().ok_or(())?;
    if object.len() != 1 {
        return Err(());
    }
    let version = object.get("version").and_then(Value::as_str).ok_or(())?;
    if version.is_empty() || version.len() > 64 || !version.chars().all(|c| c.is_ascii_graphic()) {
        return Err(());
    }
    Ok(Some(version.to_owned()))
}

async fn download_now(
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
    let requested = match requested_version(&body) {
        Ok(version) => version,
        Err(()) => return error(StatusCode::BAD_REQUEST),
    };
    let Some(state_dir) = state.state_dir.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let (needed, valid_version) = match STATE.lock() {
        Ok(mut current) => {
            if let Some(version) = requested.as_deref()
                && !current.set_selected(version)
            {
                return error(StatusCode::BAD_REQUEST);
            }
            (
                current
                    .selected()
                    .map(|available| available.asset.size.saturating_add(UPDATE_SPACE_RESERVE)),
                true,
            )
        }
        Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
    };
    if !valid_version {
        return error(StatusCode::BAD_REQUEST);
    }
    if let (Some(needed), Some(free)) = (needed, crate::available_bytes(&state_dir))
        && free < needed
    {
        if let Ok(mut current) = STATE.lock() {
            current.error = Some("storage-full".to_owned());
            current.error_detail = None;
        }
        let settings = load_settings(Some(&state_dir));
        return json_response(response_json(&settings).await);
    }
    spawn_download(state.clone(), requested);
    let settings = load_settings(Some(&state_dir));
    json_response(response_json(&settings).await)
}

/// Removes a completed downloaded update bundle so it can be downloaded again.
/// Active downloads, installations and update chains are not interrupted.
async fn discard_now(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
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
    let download = match STATE.lock() {
        Ok(mut current) => {
            if current.installing || current.chain_target.is_some() {
                return error(StatusCode::CONFLICT);
            }
            if current
                .download
                .as_ref()
                .is_some_and(|download| !download.ready)
            {
                return error(StatusCode::CONFLICT);
            }
            current.download.take()
        }
        Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
    };
    if let Some(download) = download {
        let removed = if download.path.as_os_str().is_empty() {
            Ok(())
        } else {
            fs::remove_file(&download.path)
        };
        match removed {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                if let Ok(mut current) = STATE.lock() {
                    current.download = Some(download);
                }
                return error(StatusCode::SERVICE_UNAVAILABLE);
            }
        }
        if let Ok(mut current) = STATE.lock() {
            current.error = None;
            current.error_detail = None;
        }
    }
    let settings = load_settings(Some(&state_dir));
    json_response(response_json(&settings).await)
}

async fn select_now(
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
    let requested = match requested_version(&body) {
        Ok(Some(version)) => version,
        _ => return error(StatusCode::BAD_REQUEST),
    };
    {
        let Ok(mut current) = STATE.lock() else {
            return error(StatusCode::SERVICE_UNAVAILABLE);
        };
        if !current.set_selected(&requested) {
            return error(StatusCode::BAD_REQUEST);
        }
    }
    let settings = load_settings(state.state_dir.as_deref());
    json_response(response_json(&settings).await)
}

async fn rollback_now(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let identity = match write_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if disabled().is_some() {
        return error(StatusCode::NOT_IMPLEMENTED);
    }
    if !administrator(&state, identity.user_id).await {
        return error(StatusCode::FORBIDDEN);
    }
    if updater_command().is_none() {
        return error(StatusCode::NOT_IMPLEMENTED);
    }
    if system_status().await.get("ok").and_then(Value::as_bool) != Some(true) {
        return error(StatusCode::NOT_IMPLEMENTED);
    }
    if let Some(state_dir) = state.state_dir.as_deref() {
        clear_chain_target(state_dir);
    }
    if let Ok(mut current) = STATE.lock() {
        current.chain_target = None;
    }
    let result = tokio::task::spawn_blocking(|| {
        crate::host_config::request_with_timeout(
            &json!({"op": "system-update-rollback"}),
            Duration::from_secs(90),
        )
    })
    .await;
    let settings = load_settings(state.state_dir.as_deref());
    match result {
        Ok(Ok(value)) if value.get("ok").and_then(Value::as_bool) == Some(true) => {
            json_response(response_json(&settings).await)
        }
        Ok(Ok(value)) => json_response(json!({
            "ok": false,
            "error": value.get("error").and_then(Value::as_str).unwrap_or("rollback-failed"),
        })),
        _ => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn install_now(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let identity = match write_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if disabled().is_some() {
        return error(StatusCode::NOT_IMPLEMENTED);
    }
    let requested = match requested_version(&body) {
        Ok(version) => version,
        Err(()) => return error(StatusCode::BAD_REQUEST),
    };
    if let Some(version) = requested.as_deref() {
        let Ok(mut current) = STATE.lock() else {
            return error(StatusCode::SERVICE_UNAVAILABLE);
        };
        if !current.set_selected(version) {
            return error(StatusCode::BAD_REQUEST);
        }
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
    let settings_before = load_settings(state.state_dir.as_deref());
    if settings_before.sequential {
        let Some(state_dir) = state.state_dir.clone() else {
            return error(StatusCode::SERVICE_UNAVAILABLE);
        };
        let target = match requested.clone() {
            Some(version) => Some(version),
            None => STATE
                .lock()
                .ok()
                .and_then(|current| current.selected_version.clone()),
        };
        let Some(target) = target else {
            return error(StatusCode::CONFLICT);
        };
        let installed = installed_version();
        if !compare_versions(&installed, &target).is_lt() {
            return error(StatusCode::CONFLICT);
        }
        if write_chain_target(&state_dir, &target).is_err() {
            return error(StatusCode::SERVICE_UNAVAILABLE);
        }
        if let Ok(mut current) = STATE.lock() {
            current.chain_target = Some(target.clone());
            current.installed_version = Some(installed);
            current.error = None;
            current.error_detail = None;
        }
        tokio::spawn(run_chain_step(state.clone()));
        let settings = load_settings(Some(&state_dir));
        return json_response(response_json(&settings).await);
    }
    if let Some(state_dir) = state.state_dir.as_deref() {
        let artifact_size = STATE.lock().ok().and_then(|current| {
            let download = current
                .download
                .as_ref()
                .filter(|download| download.ready)?;
            fs::metadata(&download.path)
                .ok()
                .map(|metadata| metadata.len())
        });
        if let (Some(needed), Some(free)) = (
            artifact_size.map(|size| size.saturating_add(UPDATE_SPACE_RESERVE)),
            crate::available_bytes(state_dir),
        ) && free < needed
        {
            if let Ok(mut current) = STATE.lock() {
                current.error = Some("storage-full".to_owned());
                current.error_detail = None;
            }
            let settings = load_settings(Some(state_dir));
            return json_response(response_json(&settings).await);
        }
    }
    let (path, version) = {
        let Ok(mut current) = STATE.lock() else {
            return error(StatusCode::SERVICE_UNAVAILABLE);
        };
        if current.installing {
            return error(StatusCode::CONFLICT);
        }
        let selected_version = current.selected_version.clone();
        let Some((path, version, ready)) = current.download.as_ref().map(|download| {
            (
                download.path.clone(),
                download.version.clone(),
                download.ready,
            )
        }) else {
            return error(StatusCode::CONFLICT);
        };
        if !ready || selected_version.as_deref() != Some(version.as_str()) {
            return error(StatusCode::CONFLICT);
        }
        current.installing = true;
        (path, version)
    };
    let artifact = path.clone();
    // Applying an image is privileged: the platform asks the root host-config
    // broker, which validates the artifact path and runs the helper. The
    // helper writes the inactive slot and returns; the platform then triggers
    // the reboot through the existing lifecycle path.
    let result = tokio::task::spawn_blocking(move || {
        crate::host_config::request_with_timeout(
            &json!({
                "op": "system-update-apply",
                "artifact": artifact,
            }),
            Duration::from_secs(900),
        )
    })
    .await;
    let mut applied = false;
    if let Ok(mut current) = STATE.lock() {
        current.installing = false;
        match result {
            Ok(Ok(value)) if value.get("ok").and_then(Value::as_bool) == Some(true) => {
                current.installed_version = Some(version);
                current.error = None;
                current.error_detail = None;
                applied = true;
            }
            Ok(Ok(value)) => {
                current.error = Some(
                    value
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("install-failed")
                        .to_owned(),
                );
                current.error_detail = value
                    .get("detail")
                    .and_then(Value::as_str)
                    .filter(|detail| !detail.is_empty())
                    .map(str::to_owned);
            }
            _ => {
                current.error = Some("unavailable".to_owned());
                current.error_detail = None;
            }
        }
    }
    if applied {
        if let Some(state_dir) = state.state_dir.as_deref() {
            clear_chain_target(state_dir);
        }
        if let Ok(mut current) = STATE.lock() {
            current.chain_target = None;
        }
        // The inactive slot is armed; the administrator explicitly restarts
        // rumahl OS from the update screen. Never reboot on our own.
    }
    json_response(response_json(&load_settings(state.state_dir.as_deref())).await)
}

/// Advances a pending sequential update chain by one release. The target is
/// persisted on the state volume so the chain continues across the automatic
/// reboot after each installed intermediate version.
async fn run_chain_step(state: Arc<GatewayState>) {
    let Some(state_dir) = state.state_dir.clone() else {
        return;
    };
    let Some(target) = read_chain_target(&state_dir) else {
        return;
    };
    let installed = installed_version();
    if !compare_versions(&installed, &target).is_lt() {
        clear_chain_target(&state_dir);
        if let Ok(mut current) = STATE.lock() {
            current.chain_target = None;
            current.error = None;
            current.error_detail = None;
        }
        return;
    }
    {
        let Ok(mut current) = STATE.lock() else {
            return;
        };
        if current.installing
            || current
                .download
                .as_ref()
                .is_some_and(|download| !download.ready)
        {
            return;
        }
        current.chain_target = Some(target.clone());
    }
    if updater_command().is_none() {
        return;
    }
    let status = system_status().await;
    if status.get("ok").and_then(Value::as_bool) != Some(true)
        || status.get("bootOk").and_then(Value::as_bool) != Some(true)
    {
        return;
    }
    let settings = load_settings(Some(&state_dir));
    let Ok(releases) = fetch_releases().await else {
        return;
    };
    let Some(release) = next_chain_release(&releases, &settings.channel, &installed, &target)
    else {
        clear_chain_target(&state_dir);
        if let Ok(mut current) = STATE.lock() {
            current.chain_target = None;
            current.error = Some("chain-unavailable".to_owned());
            current.error_detail = None;
        }
        return;
    };
    let Some(available) = available_from(release, &installed) else {
        return;
    };
    let version = available.version.clone();
    if read_chain_target(&state_dir).as_deref() != Some(target.as_str()) {
        return;
    }
    let existing = {
        let Ok(current) = STATE.lock() else {
            return;
        };
        current
            .download
            .as_ref()
            .filter(|download| {
                download.ready && download.version == version && download.path.is_file()
            })
            .map(|download| download.path.clone())
    };
    let (path, bytes) = if let Some(path) = existing {
        let bytes = fs::metadata(&path)
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        (path, bytes)
    } else {
        {
            let Ok(mut current) = STATE.lock() else {
                return;
            };
            if !current
                .available
                .iter()
                .any(|candidate| candidate.version == version)
            {
                current.available.push(available.clone());
            }
            current.selected_version = Some(version.clone());
            current.download = Some(Download {
                version: version.clone(),
                path: PathBuf::new(),
                bytes: 0,
                total: available.asset.size,
                ready: false,
                finalizing: false,
            });
        }
        match download_artifact(&state_dir, &available).await {
            Ok(result) => result,
            Err(code) => {
                clear_chain_target(&state_dir);
                if let Ok(mut current) = STATE.lock() {
                    current.download = None;
                    current.chain_target = None;
                    current.error = Some(code);
                    current.error_detail = None;
                }
                return;
            }
        }
    };
    {
        let Ok(mut current) = STATE.lock() else {
            return;
        };
        current.download = Some(Download {
            version: version.clone(),
            path: path.clone(),
            bytes,
            total: bytes,
            ready: true,
            finalizing: false,
        });
        current.installing = true;
        current.error = None;
        current.error_detail = None;
    }
    let artifact = path.clone();
    let result = tokio::task::spawn_blocking(move || {
        crate::host_config::request_with_timeout(
            &json!({
                "op": "system-update-apply",
                "artifact": artifact,
            }),
            Duration::from_secs(900),
        )
    })
    .await;
    let mut applied = false;
    if let Ok(mut current) = STATE.lock() {
        current.installing = false;
        match result {
            Ok(Ok(value)) if value.get("ok").and_then(Value::as_bool) == Some(true) => {
                current.installed_version = Some(version);
                current.error = None;
                current.error_detail = None;
                applied = true;
            }
            Ok(Ok(value)) => {
                current.error = Some(
                    value
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("install-failed")
                        .to_owned(),
                );
                current.error_detail = value
                    .get("detail")
                    .and_then(Value::as_str)
                    .filter(|detail| !detail.is_empty())
                    .map(str::to_owned);
                current.chain_target = None;
            }
            _ => {
                current.error = Some("unavailable".to_owned());
                current.error_detail = None;
                current.chain_target = None;
            }
        }
    }
    if !applied {
        clear_chain_target(&state_dir);
    }
    // Keep the chain target and wait for the administrator to restart. The
    // next intermediate version is applied after the reboot is confirmed.
}

/// Background check for automatic stable downloads.
pub(crate) fn start(state: Arc<GatewayState>) {
    if disabled().is_some() || STARTED.set(()).is_err() {
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    // The platform service reached its normal startup path after database
    // migrations; confirm a pending A/B boot so GRUB will not roll it back.
    handle.spawn(async move {
        tokio::time::sleep(Duration::from_secs(10)).await;
        let _ = tokio::task::spawn_blocking(|| {
            crate::host_config::request(&json!({"op": "system-update-confirm"}))
        })
        .await;
    });
    if let Some(state_dir) = state.state_dir.as_deref() {
        let chain_target = read_chain_target(state_dir);
        if let Ok(mut current) = STATE.lock() {
            current.chain_target = chain_target;
        }
    }
    let check_state = state.clone();
    handle.spawn(async move {
        tokio::time::sleep(FIRST_CHECK).await;
        loop {
            let settings = load_settings(check_state.state_dir.as_deref());
            let chain_active = check_state
                .state_dir
                .as_deref()
                .and_then(read_chain_target)
                .is_some();
            if !chain_active {
                run_check(check_state.clone(), settings.channel.clone()).await;
            }
            tokio::time::sleep(CHECK_INTERVAL).await;
        }
    });
    let chain_state = state.clone();
    handle.spawn(async move {
        tokio::time::sleep(CHAIN_START_DELAY).await;
        loop {
            run_chain_step(chain_state.clone()).await;
            tokio::time::sleep(CHAIN_INTERVAL).await;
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
                name: format!("rumahl-update-{}.tar.zst", tag.trim_start_matches('v')),
                browser_download_url: "https://github.com/rumahl/rumahl/update.tar.zst".to_owned(),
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
    fn picks_the_newest_newer_release_in_each_track() {
        let releases = vec![
            release("v1.0.0", false),
            release("v1.2.0", false),
            release("v1.2.1", false),
            release("v1.3.0", false),
            release("v1.4.0", true),
            release("v2.0.0", false),
            release("v1.1.0", false),
        ];
        let stable = pick_releases(&releases, "stable", "1.2.0");
        let versions: Vec<&str> = stable.iter().map(|r| r.tag_name.as_str()).collect();
        assert_eq!(versions, vec!["v2.0.0", "v1.3.0", "v1.2.1"]);
        let beta = pick_releases(&releases, "beta", "1.2.0");
        assert_eq!(beta.len(), 1);
        assert_eq!(beta[0].tag_name, "v1.4.0");
        assert!(pick_releases(&releases, "stable", "2.0.0").is_empty());
    }

    #[test]
    fn update_kinds_separate_patch_minor_and_major_choices() {
        assert_eq!(classify_update("1.2.0", "1.2.1"), "patch");
        assert_eq!(classify_update("1.2.0", "1.3.0"), "minor");
        assert_eq!(classify_update("1.2.0", "2.0.0"), "major");
        let available = vec![
            Available {
                version: "2.0.0".to_owned(),
                channel: "stable".to_owned(),
                kind: "major".to_owned(),
                title: String::new(),
                notes: String::new(),
                asset: ReleaseAsset {
                    name: "rumahl-update-2.0.0.tar.zst".to_owned(),
                    browser_download_url: String::new(),
                    size: 1,
                    digest: None,
                },
                page: String::new(),
            },
            Available {
                version: "1.2.1".to_owned(),
                channel: "stable".to_owned(),
                kind: "patch".to_owned(),
                title: String::new(),
                notes: String::new(),
                asset: ReleaseAsset {
                    name: "rumahl-update-1.2.1.tar.zst".to_owned(),
                    browser_download_url: String::new(),
                    size: 1,
                    digest: None,
                },
                page: String::new(),
            },
        ];
        // Current-major patch is recommended; the major release stays a choice.
        assert_eq!(recommended_version(&available).as_deref(), Some("1.2.1"));
        let mut with_minor = available.clone();
        with_minor.push(Available {
            version: "1.3.0".to_owned(),
            channel: "stable".to_owned(),
            kind: "minor".to_owned(),
            title: String::new(),
            notes: String::new(),
            asset: ReleaseAsset {
                name: "rumahl-update-1.3.0.tar.zst".to_owned(),
                browser_download_url: String::new(),
                size: 1,
                digest: None,
            },
            page: String::new(),
        });
        assert_eq!(recommended_version(&with_minor).as_deref(), Some("1.2.1"));
        let minor_and_major = vec![with_minor[0].clone(), with_minor[2].clone()];
        assert_eq!(
            recommended_version(&minor_and_major).as_deref(),
            Some("1.3.0")
        );
        let major_only = &available[..1];
        assert_eq!(recommended_version(major_only).as_deref(), Some("2.0.0"));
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
    fn dev_update_server_accepts_only_private_ip_literals() {
        assert_eq!(
            normalize_update_server_url("http://192.168.2.8:3400\n").as_deref(),
            Some("http://192.168.2.8:3400")
        );
        assert_eq!(
            normalize_update_server_url("https://10.0.0.5").as_deref(),
            Some("https://10.0.0.5")
        );
        assert_eq!(
            normalize_update_server_url("http://[fd00::5]:3400/").as_deref(),
            Some("http://[fd00::5]:3400")
        );
        for bad in [
            "http://8.8.8.8:3400",
            "http://example.com:3400",
            "http://192.168.2.8.evil.example:3400",
            "ftp://192.168.2.8:3400",
            "http://user:pass@192.168.2.8:3400",
            "http://192.168.2.8:3400/path",
            "http://192.168.2.8:3400/?x=1",
            "http://0.0.0.0:3400",
            "",
        ] {
            assert!(normalize_update_server_url(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn dev_update_assets_stay_on_the_baked_private_origin() {
        let server = "http://192.168.2.8:3400";
        assert_eq!(
            dev_asset_url(server, "/bundles/rumahl-update-1.0.1.tar.zst").as_deref(),
            Some("http://192.168.2.8:3400/bundles/rumahl-update-1.0.1.tar.zst")
        );
        assert!(dev_asset_url(server, "http://192.168.2.9:3400/bundle.tar.zst").is_none());
        assert!(dev_asset_url(server, "http://8.8.8.8/bundle.tar.zst").is_none());
        assert!(dev_asset_url(server, "https://192.168.2.8:3400/bundle.tar.zst").is_none());
        assert!(dev_asset_url(server, "http://example.com/bundle.tar.zst").is_none());
        assert!(dev_asset_url(server, "//192.168.2.8:3401/bundle.tar.zst").is_none());
    }

    #[test]
    fn sequential_chain_walks_every_intermediate_release_in_order() {
        let releases = vec![
            release("v1.0.0", false),
            release("v1.1.0", false),
            release("v1.0.2", false),
            release("v1.0.1", false),
            release("v1.2.0", false),
            release("v2.0.0", false),
        ];
        let next = next_chain_release(&releases, "stable", "1.0.0", "1.2.0").unwrap();
        assert_eq!(next.tag_name, "v1.0.1");
        let next = next_chain_release(&releases, "stable", "1.0.1", "1.2.0").unwrap();
        assert_eq!(next.tag_name, "v1.0.2");
        let next = next_chain_release(&releases, "stable", "1.0.2", "1.2.0").unwrap();
        assert_eq!(next.tag_name, "v1.1.0");
        let next = next_chain_release(&releases, "stable", "1.1.0", "1.2.0").unwrap();
        assert_eq!(next.tag_name, "v1.2.0");
        assert!(next_chain_release(&releases, "stable", "1.2.0", "1.2.0").is_none());
        // Major target also walks minor intermediates first instead of jumping.
        let next = next_chain_release(&releases, "stable", "1.0.2", "2.0.0").unwrap();
        assert_eq!(next.tag_name, "v1.1.0");
        // Beta channel only considers beta releases.
        assert!(next_chain_release(&releases, "beta", "1.0.0", "2.0.0").is_none());
    }

    #[test]
    fn chain_target_persists_and_rejects_invalid_state() {
        let directory = tempfile::tempdir().unwrap();
        assert!(read_chain_target(directory.path()).is_none());
        write_chain_target(directory.path(), "v1.2.0").unwrap();
        assert_eq!(
            read_chain_target(directory.path()).as_deref(),
            Some("1.2.0")
        );
        clear_chain_target(directory.path());
        assert!(read_chain_target(directory.path()).is_none());
        std::fs::write(
            directory.path().join(CHAIN_FILE),
            "{\"formatVersion\":1,\"target\":\"\"}",
        )
        .unwrap();
        assert!(read_chain_target(directory.path()).is_none());
    }

    #[test]
    fn development_builds_disable_updates() {
        // Tests run as debug builds; the update system must stay off.
        assert_eq!(disabled(), Some("development"));
    }
}
