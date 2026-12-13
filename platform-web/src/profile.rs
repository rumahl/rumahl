//! Personal presentation fields are scoped to the current browser session.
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
use base64::{Engine, engine::general_purpose::STANDARD};
use rumahl_ui_contracts::ShellUser;
use serde::Deserialize;
use std::sync::Arc;

pub struct BrowserProfile {
    pub display_name: String,
    pub locale: Option<String>,
    pub avatar_png: Option<Vec<u8>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Update {
    owner_id: String,
    display_name: String,
    locale: String,
    avatar: String,
}

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new()
        .route("/api/v1/shell/profile", get(load).put(save))
        .layer(DefaultBodyLimit::max(136 * 1024))
}

async fn load(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let owner = match user(&state, &headers).await {
        Ok(id) => id,
        Err(response) => return response,
    };
    let Some(sessions) = state.browser_sessions.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let Ok(Ok(profile)) = tokio::task::spawn_blocking(move || sessions.profile(owner)).await else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let mut response = axum::Json(serde_json::json!({
        "ownerId": owner.to_string(), "displayName": profile.display_name, "locale": profile.locale,
        "avatar": profile.avatar_png.map(|bytes| STANDARD.encode(bytes)).unwrap_or_default()
    }))
    .into_response();
    secure_headers(&mut response);
    response
}

// The shell rasterizes the local selection to a 128px square before sending it.
// Only accept bounded PNG thumbnails. The response is JSON, never an image URL.
fn thumbnail(data: &str) -> Result<Option<Vec<u8>>, ()> {
    if data.is_empty() {
        return Ok(None);
    }
    let bytes = STANDARD.decode(data).map_err(|_| ())?;
    if bytes.len() > 98304
        || !bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x80\0\0\0\x80")
        || !bytes.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82")
    {
        return Err(());
    }
    Ok(Some(bytes))
}

async fn save(State(state): State<Arc<GatewayState>>, headers: HeaderMap, body: Bytes) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let owner = match user(&state, &headers).await {
        Ok(id) => id,
        Err(response) => return response,
    };
    if headers.get("content-type").and_then(|h| h.to_str().ok()) != Some("application/json") {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let Ok(input) = serde_json::from_slice::<Update>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    // A window left open during an account switch may have a stale profile.
    if input.owner_id != owner.to_string() {
        return error(StatusCode::CONFLICT);
    }
    if !matches!(input.locale.as_str(), "en-US" | "de-DE")
        || ShellUser::new(input.display_name.trim(), &input.locale).is_err()
    {
        return error(StatusCode::BAD_REQUEST);
    }
    let Ok(avatar) = thumbnail(&input.avatar) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(sessions) = state.browser_sessions.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let result = tokio::task::spawn_blocking(move || {
        sessions.save_profile(
            owner,
            input.display_name.trim(),
            &input.locale,
            avatar.as_deref(),
        )
    })
    .await;
    if matches!(result, Ok(Ok(()))) {
        error(StatusCode::NO_CONTENT)
    } else {
        error(StatusCode::SERVICE_UNAVAILABLE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_rejects_non_thumbnails_and_unrelated_fields() {
        assert_eq!(thumbnail(""), Ok(None));
        assert!(thumbnail("https://example.org/a.png").is_err());
        assert!(thumbnail(&STANDARD.encode(b"<svg/>")).is_err());
        assert!(thumbnail(&STANDARD.encode(vec![0; 98305])).is_err());
        assert!(serde_json::from_str::<Update>(r#"{"ownerId":"a","displayName":"Test","locale":"de-DE","avatar":"","role":"owner"}"#).is_err());
    }
}
