//! Real network configuration for Settings → System → Network.
//!
//! The unprivileged platform service never touches `/etc` or `/var/lib/iwd`.
//! Wired DHCP/static settings and Wi-Fi profiles are validated here and then
//! applied by the root `rumahl-host-config` broker, which writes the managed
//! systemd-networkd / iwd files and reloads the network services.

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
use serde::Deserialize;
use serde_json::{Value, json};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

const MAX_WIRED_BYTES: usize = 4096;
const MAX_WIFI_BYTES: usize = 2048;

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new()
        .route("/api/v1/shell/system/network-settings", get(settings))
        .route(
            "/api/v1/shell/system/web-settings",
            get(web_settings).post(apply_web_settings),
        )
        .route(
            "/api/v1/shell/system/network/wired",
            post(apply_wired).layer(DefaultBodyLimit::max(MAX_WIRED_BYTES)),
        )
        .route(
            "/api/v1/shell/system/network/wifi",
            post(apply_wifi).layer(DefaultBodyLimit::max(MAX_WIFI_BYTES)),
        )
        .route(
            "/api/v1/shell/system/network/wifi/forget",
            post(forget_wifi).layer(DefaultBodyLimit::max(1024)),
        )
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
    let token = credential(headers).map_err(|_| error(StatusCode::UNAUTHORIZED))?;
    let identity = authenticate(state, &token).await.map_err(|value| {
        error(match value {
            crate::ShellBackendError::Unauthorized => StatusCode::UNAUTHORIZED,
            crate::ShellBackendError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        })
    })?;
    if !administrator(state, identity.user_id).await {
        return Err(error(StatusCode::FORBIDDEN));
    }
    Ok(identity)
}

fn valid_interface(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 15
        && value != "lo"
        && value != "."
        && value != ".."
        && !value.starts_with('.')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

fn valid_ssid(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 32
        && value != "."
        && value != ".."
        && !value.starts_with('.')
        && !value.chars().any(char::is_control)
        && !value.contains(['/', '\\', '\0'])
}

fn valid_wifi_password(value: &str) -> bool {
    (8..=63).contains(&value.len()) && value.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
}

fn valid_ipv4(value: &str) -> bool {
    value.parse::<Ipv4Addr>().is_ok_and(|address| {
        !address.is_unspecified()
            && !address.is_loopback()
            && !address.is_multicast()
            && !address.is_broadcast()
    })
}

fn valid_ip(value: &str) -> bool {
    value
        .parse::<IpAddr>()
        .is_ok_and(|address| !address.is_unspecified() && !address.is_multicast())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct WiredRequest {
    interface: String,
    mode: String,
    #[serde(default)]
    address: Option<String>,
    #[serde(default)]
    prefix: Option<u8>,
    #[serde(default)]
    gateway: Option<String>,
    #[serde(default)]
    dns: Vec<String>,
}

impl WiredRequest {
    fn validate(&self) -> bool {
        if !valid_interface(&self.interface) || self.dns.len() > 3 {
            return false;
        }
        if self.dns.iter().any(|server| !valid_ip(server.trim())) {
            return false;
        }
        match self.mode.as_str() {
            "auto" => true,
            "static" => {
                let address = self.address.as_deref().unwrap_or("");
                let prefix = self.prefix.unwrap_or(0);
                if !valid_ipv4(address) || !(1..=32).contains(&prefix) {
                    return false;
                }
                if let Some(gateway) = self.gateway.as_deref().filter(|value| !value.is_empty())
                    && !valid_ipv4(gateway)
                {
                    return false;
                }
                true
            }
            _ => false,
        }
    }

    fn broker_payload(&self) -> Value {
        json!({
            "op": "network-wired-apply",
            "interface": self.interface,
            "mode": self.mode,
            "address": self.address,
            "prefix": self.prefix,
            "gateway": self.gateway,
            "dns": self.dns.iter().map(|server| server.trim()).collect::<Vec<_>>(),
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct WifiRequest {
    ssid: String,
    security: String,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    hidden: bool,
}

impl WifiRequest {
    fn validate(&self) -> bool {
        if !valid_ssid(&self.ssid) {
            return false;
        }
        match self.security.as_str() {
            "open" => true,
            "psk" => self.password.as_deref().is_some_and(valid_wifi_password),
            _ => false,
        }
    }

    fn broker_payload(&self) -> Value {
        json!({
            "op": "network-wifi-apply",
            "ssid": self.ssid,
            "security": self.security,
            "password": self.password,
            "hidden": self.hidden,
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ForgetWifiRequest {
    ssid: String,
}

async fn settings(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if let Err(response) = crate::preferences::user(&state, &headers).await {
        return response;
    }
    let result = tokio::task::spawn_blocking(|| {
        crate::host_config::request(&json!({ "op": "network-settings" }))
    })
    .await;
    if let Ok(Ok(mut value)) = result
        && value.get("ok").and_then(Value::as_bool) == Some(true)
        && let Some(object) = value.as_object_mut()
    {
        object.insert("available".into(), json!(true));
        return json_response(value);
    }
    json_response(json!({ "available": false, "wired": [], "wifi": [] }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct WebSettingsRequest {
    redirect_http_to_https: bool,
}

async fn web_settings(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if let Err(response) = crate::preferences::user(&state, &headers).await {
        return response;
    }
    let result = tokio::task::spawn_blocking(|| {
        crate::host_config::request(&json!({ "op": "web-settings" }))
    })
    .await;
    if let Ok(Ok(mut value)) = result
        && value.get("ok").and_then(Value::as_bool) == Some(true)
        && let Some(object) = value.as_object_mut()
    {
        let enabled = object
            .get("redirectHttpToHttps")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        return json_response(json!({
            "available": true,
            "redirectHttpToHttps": enabled,
        }));
    }
    json_response(json!({ "available": false, "redirectHttpToHttps": false }))
}

async fn apply_web_settings(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(response) = write_identity(&state, &headers).await {
        return response;
    }
    let Ok(request) = serde_json::from_slice::<WebSettingsRequest>(&body) else {
        return json_error(StatusCode::BAD_REQUEST, "invalid-web-setting");
    };
    let enabled = request.redirect_http_to_https;
    let result = tokio::task::spawn_blocking(move || {
        crate::host_config::request(&json!({
            "op": "web-settings-apply",
            "redirectHttpToHttps": enabled,
        }))
    })
    .await;
    match result {
        Ok(Ok(value)) if value.get("ok").and_then(Value::as_bool) == Some(true) => {
            let enabled = value
                .get("redirectHttpToHttps")
                .and_then(Value::as_bool)
                .unwrap_or(enabled);
            json_response(json!({ "ok": true, "redirectHttpToHttps": enabled }))
        }
        Ok(Ok(value)) => {
            let code = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("web-config-failed");
            let status = if code.starts_with("invalid") {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::BAD_GATEWAY
            };
            json_error(status, code)
        }
        Ok(Err(crate::host_config::HostConfigError::Unavailable)) | Err(_) => {
            json_error(StatusCode::SERVICE_UNAVAILABLE, "web-config-unavailable")
        }
        Ok(Err(crate::host_config::HostConfigError::Protocol)) => {
            json_error(StatusCode::BAD_GATEWAY, "web-config-failed")
        }
    }
}

async fn apply_wired(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(response) = write_identity(&state, &headers).await {
        return response;
    }
    let Ok(request) = serde_json::from_slice::<WiredRequest>(&body) else {
        return json_error(StatusCode::BAD_REQUEST, "invalid-network-setting");
    };
    if !request.validate() {
        return json_error(StatusCode::BAD_REQUEST, "invalid-network-setting");
    }
    apply_broker(request.broker_payload()).await
}

async fn apply_wifi(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(response) = write_identity(&state, &headers).await {
        return response;
    }
    let Ok(request) = serde_json::from_slice::<WifiRequest>(&body) else {
        return json_error(StatusCode::BAD_REQUEST, "invalid-wifi-setting");
    };
    if !request.validate() {
        return json_error(StatusCode::BAD_REQUEST, "invalid-wifi-setting");
    }
    apply_broker(request.broker_payload()).await
}

async fn forget_wifi(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(response) = write_identity(&state, &headers).await {
        return response;
    }
    let Ok(request) = serde_json::from_slice::<ForgetWifiRequest>(&body) else {
        return json_error(StatusCode::BAD_REQUEST, "invalid-wifi-setting");
    };
    if !valid_ssid(&request.ssid) {
        return json_error(StatusCode::BAD_REQUEST, "invalid-wifi-setting");
    }
    apply_broker(json!({ "op": "network-wifi-forget", "ssid": request.ssid })).await
}

async fn apply_broker(payload: Value) -> Response {
    let result = tokio::task::spawn_blocking(move || crate::host_config::request(&payload)).await;
    match result {
        Ok(Ok(value)) if value.get("ok").and_then(Value::as_bool) == Some(true) => {
            json_response(json!({ "ok": true }))
        }
        Ok(Ok(value)) => {
            let code = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("network-config-failed");
            let status = if code.starts_with("invalid") {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::BAD_GATEWAY
            };
            json_error(status, code)
        }
        Ok(Err(crate::host_config::HostConfigError::Unavailable)) | Err(_) => json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "network-config-unavailable",
        ),
        Ok(Err(crate::host_config::HostConfigError::Protocol)) => {
            json_error(StatusCode::BAD_GATEWAY, "network-config-failed")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_settings_require_an_explicit_boolean() {
        let parsed = serde_json::from_str::<WebSettingsRequest>(r#"{"redirectHttpToHttps":true}"#);
        assert!(parsed.is_ok_and(|request| request.redirect_http_to_https));
        assert!(
            serde_json::from_str::<WebSettingsRequest>(r#"{"redirectHttpToHttps":"yes"}"#).is_err()
        );
        assert!(
            serde_json::from_str::<WebSettingsRequest>(r#"{"redirectHttpToHttps":true,"extra":1}"#)
                .is_err()
        );
        assert!(serde_json::from_str::<WebSettingsRequest>(r#"{}"#).is_err());
    }

    #[test]
    fn wired_requests_are_strictly_validated() {
        let valid = WiredRequest {
            interface: "eth0".into(),
            mode: "static".into(),
            address: Some("192.168.1.50".into()),
            prefix: Some(24),
            gateway: Some("192.168.1.1".into()),
            dns: vec!["1.1.1.1".into(), "2606:4700:4700::1111".into()],
        };
        assert!(valid.validate());
        assert!(
            serde_json::from_str::<WiredRequest>(
                r#"{
            "interface":"eth0","mode":"auto","extra":true
        }"#
            )
            .is_err()
        );
        for (address, prefix, gateway) in [
            ("127.0.0.1", 24, None),
            ("192.168.1.50", 0, None),
            ("192.168.1.50", 33, None),
            ("192.168.1.50", 24, Some("127.0.0.1")),
        ] {
            let request = WiredRequest {
                interface: "eth0".into(),
                mode: "static".into(),
                address: Some(address.into()),
                prefix: Some(prefix),
                gateway: gateway.map(str::to_owned),
                dns: vec![],
            };
            assert!(!request.validate());
        }
        for interface in ["../eth0", "lo", "eth0/../../x", ""] {
            let request = WiredRequest {
                interface: interface.into(),
                mode: "auto".into(),
                address: None,
                prefix: None,
                gateway: None,
                dns: vec![],
            };
            assert!(!request.validate());
        }
    }

    #[test]
    fn wifi_requests_require_valid_ssid_and_security() {
        let open = WifiRequest {
            ssid: "Guest".into(),
            security: "open".into(),
            password: None,
            hidden: false,
        };
        assert!(open.validate());
        let secured = WifiRequest {
            ssid: "Home".into(),
            security: "psk".into(),
            password: Some("a long enough password".into()),
            hidden: true,
        };
        assert!(secured.validate());
        assert!(
            !WifiRequest {
                ssid: "Home".into(),
                security: "psk".into(),
                password: Some("short".into()),
                hidden: false,
            }
            .validate()
        );
        assert!(
            !WifiRequest {
                ssid: "../etc".into(),
                security: "open".into(),
                password: None,
                hidden: false,
            }
            .validate()
        );
        let payload = secured.broker_payload();
        assert_eq!(payload["op"], "network-wifi-apply");
        assert_eq!(payload["hidden"], true);
    }
}
