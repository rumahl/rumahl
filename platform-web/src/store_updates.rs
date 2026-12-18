//! Per-account automatic app-update policy.
//!
//! The shell reads and writes this policy through `/api/v1/shell/store/updates`.
//! It is stored in the platform state directory so the choice follows the
//! account instead of a single browser profile.

use crate::server::{authenticate, credential, error, secure_headers};
use crate::{GatewayState, ShellIdentity};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

const FILE: &str = "store-updates.json";
const FORMAT_VERSION: u32 = 1;
const MAX_USERS: usize = 256;
const MAX_APPS: usize = 512;
const MAX_FILE_BYTES: u64 = 256 * 1024;
static WRITE: Mutex<()> = Mutex::new(());

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new().route(
        "/api/v1/shell/store/updates",
        get(load).put(save).layer(DefaultBodyLimit::max(64 * 1024)),
    )
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Policy {
    all: bool,
    #[serde(default)]
    apps: BTreeMap<String, bool>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Document {
    format_version: u32,
    entries: Vec<UserPolicy>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct UserPolicy {
    user_id: String,
    policy: Policy,
}

fn document_path(state_dir: &Path) -> PathBuf {
    state_dir.join(FILE)
}

fn valid_app_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 255
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn valid_policy(policy: &Policy) -> bool {
    policy.apps.len() <= MAX_APPS && policy.apps.keys().all(|id| valid_app_id(id))
}

fn load_document(path: &Path) -> Result<Document, ()> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Document {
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
    let document: Document = serde_json::from_slice(&bytes).map_err(|_| ())?;
    if document.format_version != FORMAT_VERSION
        || document.entries.len() > MAX_USERS
        || document
            .entries
            .iter()
            .any(|entry| entry.user_id.is_empty() || !valid_policy(&entry.policy))
    {
        return Err(());
    }
    Ok(document)
}

fn save_document(path: &Path, document: &Document) -> Result<(), ()> {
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

fn load_policy(state_dir: Option<&Path>, user_id: &str) -> Result<Policy, ()> {
    let Some(state_dir) = state_dir else {
        return Ok(Policy::default());
    };
    let document = load_document(&document_path(state_dir))?;
    Ok(document
        .entries
        .into_iter()
        .find(|entry| entry.user_id == user_id)
        .map(|entry| entry.policy)
        .unwrap_or_default())
}

fn save_policy(state_dir: &Path, user_id: &str, policy: Policy) -> Result<Policy, ()> {
    let _guard = WRITE.lock().map_err(|_| ())?;
    let path = document_path(state_dir);
    let mut document = load_document(&path)?;
    document.entries.retain(|entry| entry.user_id != user_id);
    if document.entries.len() >= MAX_USERS {
        document.entries.remove(0);
    }
    document.entries.push(UserPolicy {
        user_id: user_id.to_owned(),
        policy: policy.clone(),
    });
    save_document(&path, &document)?;
    Ok(policy)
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

fn json_response(value: Value) -> Response {
    let mut response = axum::Json(value).into_response();
    secure_headers(&mut response);
    response
}

async fn load(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let identity = match session_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    match load_policy(state.state_dir.as_deref(), &identity.user_id.to_string()) {
        Ok(policy) => json_response(json!({ "all": policy.all, "apps": policy.apps })),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn save(State(state): State<Arc<GatewayState>>, headers: HeaderMap, body: Bytes) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    if headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let identity = match session_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    let Some(state_dir) = state.state_dir.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let Ok(policy) = serde_json::from_slice::<Policy>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    if !valid_policy(&policy) {
        return error(StatusCode::BAD_REQUEST);
    }
    match save_policy(&state_dir, &identity.user_id.to_string(), policy) {
        Ok(policy) => json_response(json!({ "all": policy.all, "apps": policy.apps })),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}
