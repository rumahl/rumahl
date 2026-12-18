//! Personal document API. File IDs never identify host filesystem paths.
use crate::{
    GatewayState,
    preferences::{error, user},
    server::secure_headers,
};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use rumahl_core::{AuditAction, AuditActor, AuditOutcome, FileError, UserId};
use std::{collections::HashMap, sync::Arc};
pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new()
        .route(
            "/api/v1/files",
            get(list).post(create).put(relocate).delete(remove),
        )
        .route("/api/v1/files/content", get(download).put(write))
        .route(
            "/api/v1/files/permissions",
            axum::routing::put(set_permissions),
        )
        .layer(DefaultBodyLimit::max(
            rumahl_core::MAX_PERSONAL_FILE_BYTES as usize,
        ))
}
fn fail(e: FileError) -> Response {
    error(match e {
        FileError::Missing => StatusCode::NOT_FOUND,
        FileError::Invalid => StatusCode::BAD_REQUEST,
        FileError::Conflict => StatusCode::CONFLICT,
        FileError::Limit => StatusCode::PAYLOAD_TOO_LARGE,
        FileError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    })
}
fn key(q: &HashMap<String, String>, name: &str) -> Option<String> {
    q.get(name)
        .filter(|v| {
            v.as_str() == "root" || (v.len() == 32 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        })
        .cloned()
}
/// Enforces the account's personal-files budget before a write. `replaced`
/// subtracts the size of a file that is about to be overwritten.
fn enforce_quota(
    repo: &Arc<dyn rumahl_core::PersonalFiles>,
    policies: &Option<Arc<dyn crate::PolicyEngine>>,
    user: UserId,
    incoming: usize,
    replaced: Option<u64>,
) -> Result<(), FileError> {
    let quota = policies
        .clone()
        .map_or(rumahl_core::DEFAULT_PERSONAL_QUOTA_BYTES, |engine| {
            engine.personal_file_quota(user)
        });
    if quota >= rumahl_core::UNLIMITED_QUOTA_BYTES {
        return Ok(());
    }
    let used = repo.usage(user)?;
    let used = match replaced {
        Some(size) => used.saturating_sub(size),
        None => used,
    };
    if used.saturating_add(incoming as u64) > quota {
        return Err(FileError::Limit);
    }
    Ok(())
}

/// Enforces the account's per-file cap. The route body limit stays the
/// transport ceiling; this is the policy an administrator can lower per
/// account, group or device.
fn enforce_file_size(
    policies: &Option<Arc<dyn crate::PolicyEngine>>,
    user: UserId,
    incoming: usize,
) -> Result<(), FileError> {
    let maximum = policies
        .clone()
        .map_or(rumahl_core::DEFAULT_MAX_FILE_BYTES, |engine| {
            engine.max_file_bytes(user)
        });
    if maximum < rumahl_core::UNLIMITED_QUOTA_BYTES && incoming as u64 > maximum {
        return Err(FileError::Limit);
    }
    Ok(())
}

fn audit_personal_file(
    state: &GatewayState,
    user: UserId,
    name: &str,
    outcome: AuditOutcome,
) {
    let mut target = String::from("personal:");
    for character in name.chars() {
        if character.is_control() {
            continue;
        }
        if target.len() + character.len_utf8() > 200 {
            break;
        }
        target.push(character);
    }
    crate::server::record_audit(
        state,
        AuditActor::User(user),
        AuditAction::HostFileChanged,
        outcome,
        Some(&target),
    );
}

fn outcome_of<T, E>(result: &Result<Result<T, E>, tokio::task::JoinError>) -> AuditOutcome {
    match result {
        Ok(Ok(_)) => AuditOutcome::Success,
        _ => AuditOutcome::Failure,
    }
}

fn completed(r: Result<Result<(), FileError>, tokio::task::JoinError>) -> Response {
    match r {
        Ok(Ok(())) => error(StatusCode::NO_CONTENT),
        Ok(Err(e)) => fail(e),
        _ => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}
async fn list(
    State(s): State<Arc<GatewayState>>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> Response {
    let u = match user(&s, &h).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Some(p) = key(&q, "parent") else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(repo) = s.files.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let limit = q
        .get("limit")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(200)
        .clamp(1, 1000);
    let offset = q
        .get("offset")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let search = q
        .get("q")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty() && value.len() <= 255);
    match tokio::task::spawn_blocking(move || {
        repo.list_page(u, &p, offset, limit, search.as_deref())
    })
    .await
    {
        Ok(Ok((items, total))) => {
            let mut r = axum::Json(
                items
                    .into_iter()
                    .map(|f| {
                        serde_json::json!({
                            "id": f.id,
                            "parent": f.parent,
                            "name": f.name,
                            "directory": f.directory,
                            "size": f.size,
                            "children": f.children,
                            "modified": f.modified,
                            "created": f.created,
                            "accessed": f.accessed,
                            "mode": f.mode
                        })
                    })
                    .collect::<Vec<_>>(),
            )
            .into_response();
            secure_headers(&mut r);
            if let Ok(value) = HeaderValue::from_str(&total.to_string()) {
                r.headers_mut().insert("x-total-count", value);
            }
            r
        }
        Ok(Err(e)) => fail(e),
        _ => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}
async fn create(
    State(s): State<Arc<GatewayState>>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
    b: Bytes,
) -> Response {
    if !s.config.accepts_origin(&h) {
        return error(StatusCode::FORBIDDEN);
    }
    let u = match user(&s, &h).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Some(p) = key(&q, "parent") else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(n) = q.get("name").cloned() else {
        return error(StatusCode::BAD_REQUEST);
    };
    let directory = match q.get("directory").map(String::as_str) {
        Some("true") if b.is_empty() => true,
        Some("false") => false,
        _ => return error(StatusCode::BAD_REQUEST),
    };
    if h.get("content-type").and_then(|v| v.to_str().ok()) != Some("application/octet-stream") {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let Some(repo) = s.files.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let policies = s.policies.clone();
    let audit_name = n.clone();
    let result = tokio::task::spawn_blocking(move || {
        if !directory {
            enforce_file_size(&policies, u, b.len())?;
            enforce_quota(&repo, &policies, u, b.len(), None)?;
        }
        repo.create(u, &p, &n, if directory { None } else { Some(b.to_vec()) })
    })
    .await;
    audit_personal_file(&s, u, &audit_name, outcome_of(&result));
    completed(result)
}
async fn relocate(
    State(s): State<Arc<GatewayState>>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
    b: Bytes,
) -> Response {
    if !s.config.accepts_origin(&h) {
        return error(StatusCode::FORBIDDEN);
    }
    let u = match user(&s, &h).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let (Some(id), Some(p), Some(n)) = (key(&q, "id"), key(&q, "parent"), q.get("name").cloned())
    else {
        return error(StatusCode::BAD_REQUEST);
    };
    if !b.is_empty() {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(repo) = s.files.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let audit_name = n.clone();
    let result = tokio::task::spawn_blocking(move || repo.relocate(u, &id, &p, &n)).await;
    audit_personal_file(&s, u, &audit_name, outcome_of(&result));
    completed(result)
}
async fn remove(
    State(s): State<Arc<GatewayState>>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> Response {
    if !s.config.accepts_origin(&h) {
        return error(StatusCode::FORBIDDEN);
    }
    let u = match user(&s, &h).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Some(id) = key(&q, "id") else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(repo) = s.files.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let audit_name = repo
        .entry(u, &id)
        .map(|entry| entry.name)
        .unwrap_or_else(|_| id.clone());
    let result = tokio::task::spawn_blocking(move || repo.delete(u, &id)).await;
    audit_personal_file(&s, u, &audit_name, outcome_of(&result));
    completed(result)
}
async fn set_permissions(
    State(s): State<Arc<GatewayState>>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> Response {
    if !s.config.accepts_origin(&h) {
        return error(StatusCode::FORBIDDEN);
    }
    let u = match user(&s, &h).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Some(id) = key(&q, "id") else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(mode) = q
        .get("mode")
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|mode| *mode <= 0o777)
    else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(repo) = s.files.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let audit_name = repo
        .entry(u, &id)
        .map(|entry| entry.name)
        .unwrap_or_else(|_| id.clone());
    let result = tokio::task::spawn_blocking(move || repo.set_mode(u, &id, mode)).await;
    audit_personal_file(&s, u, &audit_name, outcome_of(&result));
    completed(result)
}

async fn write(
    State(s): State<Arc<GatewayState>>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
    b: Bytes,
) -> Response {
    if !s.config.accepts_origin(&h) {
        return error(StatusCode::FORBIDDEN);
    }
    let u = match user(&s, &h).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Some(id) = key(&q, "id") else {
        return error(StatusCode::BAD_REQUEST);
    };
    if h.get("content-type").and_then(|v| v.to_str().ok()) != Some("application/octet-stream") {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let Some(repo) = s.files.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let policies = s.policies.clone();
    let audit_name = repo
        .entry(u, &id)
        .map(|entry| entry.name)
        .unwrap_or_else(|_| id.clone());
    let result = tokio::task::spawn_blocking(move || {
        enforce_file_size(&policies, u, b.len())?;
        let replaced = repo.entry(u, &id).map(|entry| entry.size).ok();
        enforce_quota(&repo, &policies, u, b.len(), replaced)?;
        repo.write(u, &id, b.to_vec())
    })
    .await;
    audit_personal_file(&s, u, &audit_name, outcome_of(&result));
    completed(result)
}
async fn download(
    State(s): State<Arc<GatewayState>>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> Response {
    let u = match user(&s, &h).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Some(id) = key(&q, "id") else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(repo) = s.files.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    match tokio::task::spawn_blocking(move || repo.read(u, &id)).await {
        Ok(Ok((name, data))) => {
            let encoded = name
                .bytes()
                .map(|b| format!("%{b:02X}"))
                .collect::<String>();
            let mut r = data.into_response();
            secure_headers(&mut r);
            r.headers_mut()
                .insert("content-type", "application/octet-stream".parse().unwrap());
            r.headers_mut().insert(
                "content-disposition",
                format!("attachment; filename=\"download\"; filename*=UTF-8''{encoded}")
                    .parse()
                    .unwrap(),
            );
            r
        }
        Ok(Err(e)) => fail(e),
        _ => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}
