//! Per-app diagnostics: the recorded image environment and storage usage.
//!
//! The sibling of the platform configuration view. Both routes are gated by
//! the same advanced-mode policy and show the same class of information: what
//! a container image brought with itself (captured at import time by the
//! runtime supervisor and recorded by the service) and how much of its
//! configured storage an app currently uses. Names that could carry a
//! credential were already filtered before the record reached the provider.

use crate::{
    AppAccessError, AppEnvironmentEntry, GatewayState, ShellBackendError, ShellIdentity,
    server::{authenticate, credential, error, secure_headers},
};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path as UrlPath, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use rumahl_core::{BrowserProfileId, InstallationId};
use std::{collections::HashMap, sync::Arc};

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    // Distinct from `/runtime`, which is the runtime control state: these are
    // the diagnostic views.
    Router::new()
        .route("/api/v1/shell/apps/{id}/image", get(load))
        .route("/api/v1/shell/apps/{id}/storage", get(storage))
        .route(
            "/api/v1/shell/apps/{id}/environment",
            get(environment)
                .put(update_environment)
                .layer(DefaultBodyLimit::max(64 * 1024)),
        )
        .route(
            "/api/v1/shell/apps/{id}/lifecycle",
            get(lifecycle)
                .put(update_lifecycle)
                .layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/v1/shell/apps/{id}/ports",
            get(ports)
                .put(update_ports)
                .layer(DefaultBodyLimit::max(16 * 1024)),
        )
}

#[allow(clippy::result_large_err)]
async fn identity_of(
    state: &Arc<GatewayState>,
    headers: &HeaderMap,
) -> Result<ShellIdentity, Response> {
    let token = credential(headers).map_err(|_| error(StatusCode::UNAUTHORIZED))?;
    authenticate(state, &token).await.map_err(|value| {
        error(match value {
            ShellBackendError::Unauthorized => StatusCode::UNAUTHORIZED,
            ShellBackendError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        })
    })
}

async fn load(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let identity = match identity_of(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if query.len() != 2 {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(installation) = query.get("installationId") else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(device) = query
        .get("device")
        .and_then(|value| BrowserProfileId::parse(value))
    else {
        return error(StatusCode::BAD_REQUEST);
    };
    // Same gate as the platform configuration: an advanced surface.
    let Some(mode_repository) = state.os_mode.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let mode =
        match tokio::task::spawn_blocking(move || mode_repository.load(identity.user_id, device))
            .await
        {
            Ok(Ok(settings)) => settings.effective_mode(),
            Ok(Err(_)) => return error(StatusCode::SERVICE_UNAVAILABLE),
            Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
        };
    if !mode.policy().can_view_platform_config() {
        return error(StatusCode::FORBIDDEN);
    }
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let installation_for_call = installation.clone();
    let id_for_call = id.clone();
    match tokio::task::spawn_blocking(move || {
        apps.app_runtime_environment(identity, &id_for_call, &installation_for_call)
    })
    .await
    {
        Ok(Ok(environment)) => {
            let mut response = axum::Json(serde_json::json!({
                "id": id,
                "installationId": installation,
                "runtime": environment.runtime,
                "image": environment.image,
                "entries": environment
                    .entries
                    .iter()
                    .map(|entry| serde_json::json!({
                        "name": entry.name,
                        "value": entry.value,
                    }))
                    .collect::<Vec<_>>(),
            }))
            .into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(AppAccessError::Denied)) => {
            eprintln!("[dbg] denied");
            error(StatusCode::NOT_FOUND)
        }
        Ok(Err(AppAccessError::ConsentRequired)) => error(StatusCode::CONFLICT),
        Ok(Err(AppAccessError::Unavailable)) => {
            eprintln!("[dbg] unavailable");
            error(StatusCode::SERVICE_UNAVAILABLE)
        }
        Ok(Err(AppAccessError::SystemComponentRequired { .. })) => {
            error(StatusCode::SERVICE_UNAVAILABLE)
        }
        Ok(Err(error)) => crate::app_error(error),
        Err(join) => {
            eprintln!("[dbg] join error: {join:?}");
            error(StatusCode::SERVICE_UNAVAILABLE)
        }
    }
}

/// Storage usage of one app's private data directory. Gated like the data
/// browser it belongs to: advanced mode only, and always the calling user's
/// own installation.
async fn storage(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let identity = match identity_of(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if query.len() != 2 {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(installation) = query.get("installationId") else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(device) = query
        .get("device")
        .and_then(|value| BrowserProfileId::parse(value))
    else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(mode_repository) = state.os_mode.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let mode =
        match tokio::task::spawn_blocking(move || mode_repository.load(identity.user_id, device))
            .await
        {
            Ok(Ok(settings)) => settings.effective_mode(),
            Ok(Err(_)) => return error(StatusCode::SERVICE_UNAVAILABLE),
            Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
        };
    if !mode.policy().can_browse_system_files() {
        return error(StatusCode::FORBIDDEN);
    }
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let installation_for_call = installation.clone();
    let id_for_call = id.clone();
    match tokio::task::spawn_blocking(move || {
        apps.app_storage(identity, &id_for_call, &installation_for_call)
    })
    .await
    {
        Ok(Ok(info)) => {
            let mut response = axum::Json(serde_json::json!({
                "id": id,
                "installationId": installation,
                "usedBytes": info.used_bytes,
                "quotaBytes": info.quota_bytes,
                "dynamic": info.dynamic,
            }))
            .into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(AppAccessError::Denied)) => error(StatusCode::NOT_FOUND),
        Ok(Err(AppAccessError::ConsentRequired)) => error(StatusCode::CONFLICT),
        Ok(Err(AppAccessError::Unavailable)) => error(StatusCode::SERVICE_UNAVAILABLE),
        Ok(Err(AppAccessError::SystemComponentRequired { .. })) => {
            error(StatusCode::SERVICE_UNAVAILABLE)
        }
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}


fn environment_response(
    id: &str,
    installation: &str,
    entries: &[AppEnvironmentEntry],
    restarted: Option<bool>,
) -> Response {
    let entries: Vec<_> = entries
        .iter()
        .map(|entry| serde_json::json!({"name": entry.name, "value": entry.value}))
        .collect();
    let mut document = serde_json::json!({
        "environmentVersion": 1,
        "id": id,
        "installationId": installation,
        "environment": entries,
    });
    if let Some(restarted) = restarted {
        document["restarted"] = serde_json::Value::Bool(restarted);
    }
    let mut response = axum::Json(document).into_response();
    secure_headers(&mut response);
    response
}

async fn environment(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let identity = match identity_of(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if query.len() != 1 {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(installation) = query.get("installationId").cloned() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if InstallationId::parse(&installation).is_err() {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let id_for_call = id.clone();
    let installation_for_call = installation.clone();
    match tokio::task::spawn_blocking(move || {
        apps.app_environment(identity, &id_for_call, &installation_for_call)
    })
    .await
    {
        Ok(Ok(entries)) => environment_response(&id, &installation, &entries, None),
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn update_environment(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let identity = match identity_of(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if query.len() != 1 {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(installation) = query.get("installationId").cloned() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if InstallationId::parse(&installation).is_err() {
        return error(StatusCode::BAD_REQUEST);
    }
    if headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(object) = value.as_object() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if object.len() != 1 || !object.contains_key("environment") {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(array) = object.get("environment").and_then(serde_json::Value::as_array) else {
        return error(StatusCode::BAD_REQUEST);
    };
    if array.len() > 64 {
        return error(StatusCode::BAD_REQUEST);
    }
    let mut entries = Vec::with_capacity(array.len());
    for entry in array {
        let Some(item) = entry.as_object() else {
            return error(StatusCode::BAD_REQUEST);
        };
        if item.len() != 2
            || item
                .keys()
                .any(|key| key != "name" && key != "value")
        {
            return error(StatusCode::BAD_REQUEST);
        }
        let (Some(name), Some(value)) = (
            item.get("name").and_then(serde_json::Value::as_str),
            item.get("value").and_then(serde_json::Value::as_str),
        ) else {
            return error(StatusCode::BAD_REQUEST);
        };
        if name.is_empty()
            || name.len() > 128
            || value.len() > 4096
            || value.chars().any(|character| matches!(character, '\0' | '\n' | '\r'))
        {
            return error(StatusCode::BAD_REQUEST);
        }
        entries.push(AppEnvironmentEntry {
            name: name.to_owned(),
            value: value.to_owned(),
        });
    }
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let id_for_call = id.clone();
    let installation_for_call = installation.clone();
    match tokio::task::spawn_blocking(move || {
        apps.update_app_environment(identity, &id_for_call, &installation_for_call, entries)
    })
    .await
    {
        Ok(Ok(update)) => {
            environment_response(&id, &installation, &update.entries, Some(update.restarted))
        }
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}


fn lifecycle_response(id: &str, installation: &str, lifecycle: &str) -> Response {
    let mut response = axum::Json(serde_json::json!({
        "lifecycleVersion": 1,
        "id": id,
        "installationId": installation,
        "lifecycle": lifecycle,
    }))
    .into_response();
    secure_headers(&mut response);
    response
}

async fn lifecycle(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let identity = match identity_of(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if query.len() != 1 {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(installation) = query.get("installationId").cloned() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if InstallationId::parse(&installation).is_err() {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let id_for_call = id.clone();
    let installation_for_call = installation.clone();
    match tokio::task::spawn_blocking(move || {
        apps.app_lifecycle(identity, &id_for_call, &installation_for_call)
    })
    .await
    {
        Ok(Ok(lifecycle)) => lifecycle_response(&id, &installation, &lifecycle),
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn update_lifecycle(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let identity = match identity_of(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if query.len() != 1 {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(installation) = query.get("installationId").cloned() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if InstallationId::parse(&installation).is_err() {
        return error(StatusCode::BAD_REQUEST);
    }
    if headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(object) = value.as_object() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if object.len() != 1 {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(lifecycle) = object.get("lifecycle").and_then(serde_json::Value::as_str) else {
        return error(StatusCode::BAD_REQUEST);
    };
    if !matches!(lifecycle, "always-on" | "on-demand") {
        return error(StatusCode::BAD_REQUEST);
    }
    let lifecycle = lifecycle.to_owned();
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let id_for_call = id.clone();
    let installation_for_call = installation.clone();
    match tokio::task::spawn_blocking(move || {
        apps.update_app_lifecycle(identity, &id_for_call, &installation_for_call, &lifecycle)
    })
    .await
    {
        Ok(Ok(lifecycle)) => lifecycle_response(&id, &installation, &lifecycle),
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}


fn ports_response(
    id: &str,
    installation: &str,
    ports: &[crate::AppServicePort],
    restarted: Option<bool>,
) -> Response {
    let ports: Vec<_> = ports
        .iter()
        .map(|port| {
            serde_json::json!({
                "key": port.key,
                "service": port.service,
                "containerPort": port.container_port,
                "protocols": port.protocols,
                "hostPort": port.host_port,
                "automaticPort": port.automatic_port,
                "manual": port.manual,
                "requestedPort": port.requested_port,
            })
        })
        .collect();
    let mut document = serde_json::json!({
        "portsVersion": 1,
        "id": id,
        "installationId": installation,
        "ports": ports,
    });
    if let Some(restarted) = restarted {
        document["restarted"] = serde_json::Value::Bool(restarted);
    }
    let mut response = axum::Json(document).into_response();
    secure_headers(&mut response);
    response
}

async fn ports(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let identity = match identity_of(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if query.len() != 1 {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(installation) = query.get("installationId").cloned() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if InstallationId::parse(&installation).is_err() {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let id_for_call = id.clone();
    let installation_for_call = installation.clone();
    match tokio::task::spawn_blocking(move || {
        apps.app_service_ports(identity, &id_for_call, &installation_for_call)
    })
    .await
    {
        Ok(Ok(ports)) => ports_response(&id, &installation, &ports, None),
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn update_ports(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let identity = match identity_of(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if query.len() != 1 {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(installation) = query.get("installationId").cloned() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if InstallationId::parse(&installation).is_err() {
        return error(StatusCode::BAD_REQUEST);
    }
    if headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(object) = value.as_object() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if object.len() != 1 || !object.contains_key("ports") {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(array) = object.get("ports").and_then(serde_json::Value::as_array) else {
        return error(StatusCode::BAD_REQUEST);
    };
    if array.len() > 64 {
        return error(StatusCode::BAD_REQUEST);
    }
    let mut changes = Vec::with_capacity(array.len());
    for entry in array {
        let Some(item) = entry.as_object() else {
            return error(StatusCode::BAD_REQUEST);
        };
        if item.len() != 2 || item.keys().any(|key| key != "key" && key != "port") {
            return error(StatusCode::BAD_REQUEST);
        }
        let Some(key) = item.get("key").and_then(serde_json::Value::as_str) else {
            return error(StatusCode::BAD_REQUEST);
        };
        if key.is_empty()
            || key.len() > 160
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b':'))
        {
            return error(StatusCode::BAD_REQUEST);
        }
        let port = match item.get("port") {
            Some(serde_json::Value::Null) => None,
            Some(value) => {
                let Some(port) = value.as_u64().and_then(|port| u16::try_from(port).ok()) else {
                    return error(StatusCode::BAD_REQUEST);
                };
                if port == 0 {
                    return error(StatusCode::BAD_REQUEST);
                }
                Some(port)
            }
            None => return error(StatusCode::BAD_REQUEST),
        };
        changes.push(crate::AppServicePortChange {
            key: key.to_owned(),
            port,
        });
    }
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let id_for_call = id.clone();
    let installation_for_call = installation.clone();
    match tokio::task::spawn_blocking(move || {
        apps.update_app_service_ports(identity, &id_for_call, &installation_for_call, changes)
    })
    .await
    {
        Ok(Ok(update)) => ports_response(&id, &installation, &update.ports, Some(update.restarted)),
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}
