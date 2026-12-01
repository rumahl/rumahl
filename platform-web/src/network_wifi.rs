//! Wi-Fi discovery and connection.
//!
//! The platform never talks to iwd directly. It validates the request, forwards
//! it to the root host-config broker and returns the broker's view of the
//! station. The same translation is used by the unprovisioned setup page (an
//! actor who can already create the first administrator) and by the signed-in
//! Network settings, which requires an administrator for every change.
//!
//! No passphrase is echoed, logged or written outside `/var/lib/iwd` on the
//! device; the broker writes the iwd profile with mode 0600.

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
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

const MAX_INTERFACE: usize = 15;
const MAX_SSID: usize = 32;
const MAX_PASSPHRASE: usize = 63;

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new()
        .route(
            "/api/v1/shell/network/wifi",
            get(get_wifi)
                .post(scan_wifi)
                .layer(DefaultBodyLimit::max(1024)),
        )
        .route(
            "/api/v1/shell/network/wifi/connect",
            post(connect_wifi).layer(DefaultBodyLimit::max(2048)),
        )
        .route(
            "/api/v1/shell/network/wifi/disconnect",
            post(disconnect_wifi).layer(DefaultBodyLimit::max(1024)),
        )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ConnectRequest {
    interface: Option<String>,
    ssid: String,
    #[serde(default)]
    passphrase: String,
}

fn valid_interface(value: &str) -> bool {
    (1..=MAX_INTERFACE).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b':' | b'-'))
        && !value.starts_with(|character: char| character.is_ascii_digit())
}

fn bounded(value: Option<&str>, max: usize) -> bool {
    value.is_none_or(|value| value.len() <= max)
}

/// One broker call. Blocking iwctl work stays off the async runtime.
async fn broker(payload: Value) -> Option<Value> {
    tokio::task::spawn_blocking(move || crate::host_config::request(&payload))
        .await
        .ok()
        .and_then(Result::ok)
}

pub(crate) async fn wifi_state(scan: bool, interface: Option<String>) -> Value {
    let mut payload = json!({ "op": if scan { "wifi-scan" } else { "wifi" } });
    if let Some(interface) = interface {
        payload["interface"] = Value::String(interface);
    }
    match broker(payload).await {
        Some(value) if value.get("ok").and_then(Value::as_bool) == Some(true) => value,
        Some(value) => json!({
            "ok": false,
            "error": value.get("error").and_then(Value::as_str).unwrap_or("unavailable"),
        }),
        None => json!({ "ok": false, "error": "unavailable" }),
    }
}

pub(crate) async fn wifi_connect(
    interface: Option<String>,
    ssid: String,
    passphrase: String,
) -> Value {
    let mut payload = json!({ "op": "wifi-connect", "ssid": ssid, "passphrase": passphrase });
    if let Some(interface) = interface {
        payload["interface"] = Value::String(interface);
    }
    match broker(payload).await {
        Some(value) if value.get("ok").and_then(Value::as_bool) == Some(true) => value,
        Some(value) => json!({
            "ok": false,
            "error": value.get("error").and_then(Value::as_str).unwrap_or("wifi-connect-failed"),
        }),
        None => json!({ "ok": false, "error": "unavailable" }),
    }
}

pub(crate) async fn wifi_disconnect(interface: Option<String>) -> Value {
    let mut payload = json!({ "op": "wifi-disconnect" });
    if let Some(interface) = interface {
        payload["interface"] = Value::String(interface);
    }
    match broker(payload).await {
        Some(value) if value.get("ok").and_then(Value::as_bool) == Some(true) => value,
        Some(value) => json!({
            "ok": false,
            "error": value.get("error").and_then(Value::as_str).unwrap_or("wifi-disconnect-failed"),
        }),
        None => json!({ "ok": false, "error": "unavailable" }),
    }
}

/// Setup and settings share the payload; only `administrator` differs.
fn payload(value: Value, administrator: bool) -> Value {
    let mut object = match value {
        Value::Object(object) => object,
        _ => serde_json::Map::new(),
    };
    object.insert("wifiVersion".to_owned(), Value::from(1));
    object.insert("administrator".to_owned(), Value::Bool(administrator));
    Value::Object(object)
}

fn json_response(value: Value) -> Response {
    let mut response = axum::Json(value).into_response();
    secure_headers(&mut response);
    response
}

fn json_error(status: StatusCode, code: &str) -> Response {
    let mut response = axum::Json(json!({ "error": code })).into_response();
    *response.status_mut() = status;
    secure_headers(&mut response);
    response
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

fn interface_argument(value: Option<&Value>) -> Result<Option<String>, &'static str> {
    let Some(value) = value else {
        return Ok(None);
    };
    let Some(text) = value.as_str() else {
        return Err("invalid-interface");
    };
    if !valid_interface(text) {
        return Err("invalid-interface");
    }
    Ok(Some(text.to_owned()))
}

async fn get_wifi(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let identity = match session_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    let admin = administrator(&state, identity.user_id).await;
    json_response(payload(wifi_state(false, None).await, admin))
}

async fn scan_wifi(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let identity = match session_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    let admin = administrator(&state, identity.user_id).await;
    if !admin {
        return error(StatusCode::FORBIDDEN);
    }
    json_response(payload(wifi_state(true, None).await, true))
}

async fn connect_wifi(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !valid_origin(&headers, &state.config.public_origin) {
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
    if !administrator(&state, identity.user_id).await {
        return error(StatusCode::FORBIDDEN);
    }
    let Ok(request) = serde_json::from_slice::<ConnectRequest>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    if !bounded(request.interface.as_deref(), MAX_INTERFACE)
        || request
            .interface
            .as_deref()
            .is_some_and(|value| !valid_interface(value))
        || request.ssid.is_empty()
        || request.ssid.len() > MAX_SSID
        || request.passphrase.len() > MAX_PASSPHRASE
    {
        return error(StatusCode::BAD_REQUEST);
    }
    let (ssid, passphrase) = (request.ssid, request.passphrase);
    let result = wifi_connect(request.interface, ssid, passphrase).await;
    record(&state, identity.user_id, &result).await;
    if result.get("ok").and_then(Value::as_bool) == Some(true) {
        json_response(payload(result, true))
    } else {
        json_response(result)
    }
}

async fn disconnect_wifi(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !valid_origin(&headers, &state.config.public_origin) {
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
    if !administrator(&state, identity.user_id).await {
        return error(StatusCode::FORBIDDEN);
    }
    let interface = if body.is_empty() {
        None
    } else {
        let Ok(request) = serde_json::from_slice::<Value>(&body) else {
            return error(StatusCode::BAD_REQUEST);
        };
        match interface_argument(request.get("interface")) {
            Ok(interface) => interface,
            Err(code) => return json_error(StatusCode::BAD_REQUEST, code),
        }
    };
    let result = wifi_disconnect(interface).await;
    record(&state, identity.user_id, &result).await;
    json_response(result)
}

async fn record(state: &Arc<GatewayState>, user: rumahl_core::UserId, result: &Value) {
    let success = result.get("ok").and_then(Value::as_bool) == Some(true);
    crate::server::record_audit(
        state,
        rumahl_core::AuditActor::User(user),
        rumahl_core::AuditAction::Maintenance,
        if success {
            rumahl_core::AuditOutcome::Success
        } else {
            rumahl_core::AuditOutcome::Denied
        },
        Some("network-wifi"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_requests_reject_unknown_fields_and_traversal() {
        let ok: ConnectRequest =
            serde_json::from_str(r#"{"ssid":"Home","passphrase":"secret123"}"#).unwrap();
        assert_eq!(ok.ssid, "Home");
        assert!(ok.interface.is_none());
        assert!(serde_json::from_str::<ConnectRequest>(r#"{"ssid":"Home","extra":true}"#).is_err());
        assert!(!valid_interface("../../etc"));
        assert!(!valid_interface("1wlan0"));
        assert!(valid_interface("wlan0"));
    }

    #[test]
    fn payload_marks_the_surface_and_keeps_broker_fields() {
        let value = payload(
            json!({"ok": true, "available": true, "networks": []}),
            false,
        );
        assert_eq!(value["wifiVersion"], 1);
        assert_eq!(value["administrator"], false);
        assert_eq!(value["available"], true);
    }
}
