//! Bounded container output for installed apps.
//!
//! The platform service never talks to Docker directly: it forwards the
//! validated query to the runtime adapter, which asks the authenticated
//! supervisor. This route exposes history and incremental polling over the
//! same session/installation authorization as the rest of the app surface.

use crate::{
    AppAccessError, GatewayState, ShellBackendError, ShellIdentity,
    server::{authenticate, credential, error, secure_headers},
};
use axum::{
    Router,
    extract::{Path as UrlPath, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use rumahl_core::{InstallationId, RuntimeLogQuery};
use std::{collections::HashMap, sync::Arc};

const MAX_LOG_TAIL: u16 = 1000;
const MAX_LOG_BOUND_BYTES: usize = 64;
const DEFAULT_HISTORY_TAIL: u16 = 500;

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new().route("/api/v1/shell/apps/{id}/logs", get(logs))
}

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

fn valid_log_bound(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_LOG_BOUND_BYTES
        && value.bytes().all(|byte| {
            byte.is_ascii_digit() || matches!(byte, b'-' | b':' | b'.' | b'T' | b'Z' | b'+')
        })
}

#[allow(clippy::result_large_err)]
fn parse_query(query: &HashMap<String, String>) -> Result<(String, RuntimeLogQuery), Response> {
    if query.is_empty() || query.len() > 4 {
        return Err(error(StatusCode::BAD_REQUEST));
    }
    for key in query.keys() {
        if !matches!(key.as_str(), "installationId" | "tail" | "since" | "until") {
            return Err(error(StatusCode::BAD_REQUEST));
        }
    }
    let installation = query
        .get("installationId")
        .ok_or_else(|| error(StatusCode::BAD_REQUEST))?;
    InstallationId::parse(installation).map_err(|_| error(StatusCode::BAD_REQUEST))?;
    let tail = match query.get("tail") {
        Some(value) => value
            .parse::<u16>()
            .ok()
            .filter(|tail| *tail > 0 && *tail <= MAX_LOG_TAIL)
            .ok_or_else(|| error(StatusCode::BAD_REQUEST))?,
        None => DEFAULT_HISTORY_TAIL,
    };
    let since = match query.get("since") {
        Some(value) if valid_log_bound(value) => Some(value.clone()),
        Some(_) => return Err(error(StatusCode::BAD_REQUEST)),
        None => None,
    };
    let until = match query.get("until") {
        Some(value) if valid_log_bound(value) => Some(value.clone()),
        Some(_) => return Err(error(StatusCode::BAD_REQUEST)),
        None => None,
    };
    Ok((installation.clone(), RuntimeLogQuery { tail, since, until }))
}

fn app_error(value: AppAccessError) -> Response {
    match value {
        AppAccessError::Denied => error(StatusCode::NOT_FOUND),
        AppAccessError::Unavailable | AppAccessError::SystemComponentRequired { .. } => {
            error(StatusCode::SERVICE_UNAVAILABLE)
        }
        AppAccessError::ConsentRequired => error(StatusCode::CONFLICT),
        value @ AppAccessError::Action { .. } => crate::app_error(value),
    }
}

async fn logs(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let identity = match identity_of(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    let (installation, log_query) = match parse_query(&query) {
        Ok(values) => values,
        Err(response) => return response,
    };
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let id_for_call = id.clone();
    let installation_for_call = installation.clone();
    let result = tokio::task::spawn_blocking(move || {
        apps.runtime_logs(identity, &id_for_call, &installation_for_call, &log_query)
    })
    .await;
    match result {
        Ok(Ok(page)) => {
            let lines: Vec<serde_json::Value> = page
                .lines
                .iter()
                .map(|line| {
                    serde_json::json!({
                        "timestamp": line.timestamp,
                        "stream": line.stream,
                        "service": line.service,
                        "message": line.message,
                    })
                })
                .collect();
            let mut response = axum::Json(serde_json::json!({
                "logsVersion": 1,
                "id": id,
                "installationId": installation,
                "lines": lines,
                "truncated": page.truncated,
            }))
            .into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(value)) => app_error(value),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::response::IntoResponse;

    fn params(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn parses_bounded_log_queries() {
        let installation = InstallationId::new().to_string();
        let (parsed, query) = parse_query(&params(&[
            ("installationId", &installation),
            ("tail", "120"),
            ("since", "2026-12-15T18:00:00Z"),
            ("until", "2026-12-15T18:05:00Z"),
        ]))
        .unwrap();
        assert_eq!(parsed, installation);
        assert_eq!(query.tail, 120);
        assert_eq!(query.since.as_deref(), Some("2026-12-15T18:00:00Z"));
        assert_eq!(query.until.as_deref(), Some("2026-12-15T18:05:00Z"));

        let (_, defaults) = parse_query(&params(&[("installationId", &installation)])).unwrap();
        assert_eq!(defaults.tail, DEFAULT_HISTORY_TAIL);
        assert_eq!(defaults.since, None);
    }

    #[test]
    fn rejects_unknown_and_out_of_range_log_queries() {
        let installation = InstallationId::new().to_string();
        let long_until = "x".repeat(65);
        let cases: Vec<Vec<(&str, &str)>> = vec![
            vec![],
            vec![("installationId", installation.as_str()), ("tail", "0")],
            vec![("installationId", installation.as_str()), ("tail", "1001")],
            vec![("installationId", installation.as_str()), ("tail", "many")],
            vec![
                ("installationId", installation.as_str()),
                ("since", "now; rm"),
            ],
            vec![
                ("installationId", installation.as_str()),
                ("until", long_until.as_str()),
            ],
            vec![("installationId", "not-an-installation")],
            vec![("installationId", installation.as_str()), ("extra", "1")],
        ];
        for pairs in cases {
            let response = parse_query(&params(&pairs)).unwrap_err().into_response();
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        }
    }
}
