//! Server-side cache of Store artwork URLs for installed apps.
//!
//! The Store catalog is the source of truthful app logos, but the shell may be
//! opened from a different device or origin after a reboot (for example after
//! the device IP changes). Keeping the mapping on the persistent data volume
//! lets the desktop and launcher rehydrate real app icons without depending on
//! any browser's localStorage.
use crate::{
    GatewayState,
    preferences::{error, user},
    server::secure_headers,
};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
};

const APP_ICONS_FILE: &str = "app-icons.json";
const MAX_ICONS: usize = 512;
const MAX_ID_BYTES: usize = 256;
const MAX_URL_BYTES: usize = 2048;
const MAX_BODY_BYTES: usize = 512 * 1024;

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new().route(
        "/api/v1/shell/app-icons",
        get(load_icons)
            .put(save_icons)
            .layer(DefaultBodyLimit::max(MAX_BODY_BYTES)),
    )
}

fn icon_file(state: &GatewayState) -> Option<PathBuf> {
    state.state_dir.as_ref().map(|dir| dir.join(APP_ICONS_FILE))
}

fn valid_icon_url(url: &str) -> bool {
    if url.is_empty() || url.len() > MAX_URL_BYTES || url.chars().any(char::is_control) {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("/")
        || lower.starts_with("data:image/")
    {
        !lower.starts_with("javascript:") && !lower.starts_with("data:text/")
    } else {
        false
    }
}

fn valid_app_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_BYTES
        && !id.chars().any(char::is_control)
        && id != "."
        && id != ".."
}

fn read_icons(path: &Path) -> BTreeMap<String, String> {
    let Ok(metadata) = std::fs::metadata(path) else {
        return BTreeMap::new();
    };
    if metadata.len() > (MAX_BODY_BYTES as u64) {
        return BTreeMap::new();
    }
    let Ok(bytes) = std::fs::read(path) else {
        return BTreeMap::new();
    };
    let Ok(Value::Object(object)) = serde_json::from_slice::<Value>(&bytes) else {
        return BTreeMap::new();
    };
    let mut icons = BTreeMap::new();
    for (id, value) in object {
        if icons.len() >= MAX_ICONS {
            break;
        }
        if let Some(url) = value.as_str()
            && valid_app_id(&id)
            && valid_icon_url(url)
        {
            icons.insert(id, url.to_owned());
        }
    }
    icons
}

fn write_icons(path: &Path, icons: &BTreeMap<String, String>) -> std::io::Result<()> {
    let Some(parent) = path.parent() else {
        return Err(std::io::Error::other(
            "app icon cache has no parent directory",
        ));
    };
    std::fs::create_dir_all(parent)?;
    let mut entries = Map::new();
    for (id, url) in icons.iter().take(MAX_ICONS) {
        entries.insert(id.clone(), Value::String(url.clone()));
    }
    let body = serde_json::to_vec(&Value::Object(entries))
        .map_err(|_| std::io::Error::other("app icon cache could not be encoded"))?;
    let temporary = parent.join(format!(".app-icons.{}.tmp", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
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

fn icons_response(icons: &BTreeMap<String, String>) -> Response {
    let mut response = axum::Json(json!({
        "appIconsVersion": 1,
        "icons": icons,
    }))
    .into_response();
    secure_headers(&mut response);
    response
}

async fn load_icons(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if let Err(response) = user(&state, &headers).await {
        return response;
    }
    let Some(path) = icon_file(&state) else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    match tokio::task::spawn_blocking(move || read_icons(&path)).await {
        Ok(icons) => icons_response(&icons),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn save_icons(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    if headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    if body.len() > MAX_BODY_BYTES {
        return error(StatusCode::PAYLOAD_TOO_LARGE);
    }
    if let Err(response) = user(&state, &headers).await {
        return response;
    }
    let Some(path) = icon_file(&state) else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let Ok(Value::Object(root)) = serde_json::from_slice::<Value>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(Value::Object(incoming)) = root.get("icons") else {
        return error(StatusCode::BAD_REQUEST);
    };
    if incoming.len() > MAX_ICONS {
        return error(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let mut updates = Vec::with_capacity(incoming.len());
    for (id, value) in incoming {
        let Some(url) = value.as_str() else {
            return error(StatusCode::BAD_REQUEST);
        };
        if !valid_app_id(id) || !valid_icon_url(url) {
            return error(StatusCode::BAD_REQUEST);
        }
        updates.push((id.clone(), url.to_owned()));
    }
    let result = tokio::task::spawn_blocking(move || {
        let mut icons = read_icons(&path);
        for (id, url) in updates {
            if !icons.contains_key(&id) && icons.len() >= MAX_ICONS {
                break;
            }
            icons.insert(id, url);
        }
        write_icons(&path, &icons)?;
        Ok::<_, std::io::Error>(icons)
    })
    .await;
    match result {
        Ok(Ok(icons)) => icons_response(&icons),
        Ok(Err(_)) | Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_and_filters_icon_mappings() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(APP_ICONS_FILE);
        let mut icons = BTreeMap::new();
        icons.insert(
            "com.example.notes".to_owned(),
            "https://store.example/notes.png".to_owned(),
        );
        icons.insert(
            "com.example.invalid".to_owned(),
            "javascript:alert(1)".to_owned(),
        );
        write_icons(&path, &icons).unwrap();
        let loaded = read_icons(&path);
        assert_eq!(
            loaded.get("com.example.notes").map(String::as_str),
            Some("https://store.example/notes.png")
        );
        assert!(!loaded.contains_key("com.example.invalid"));
        assert!(valid_icon_url("/assets/icon.svg"));
        assert!(valid_icon_url("data:image/svg+xml;base64,PHN2Zz4="));
        assert!(!valid_icon_url("javascript:alert(1)"));
        assert!(!valid_icon_url("file:///etc/passwd"));
    }
}
