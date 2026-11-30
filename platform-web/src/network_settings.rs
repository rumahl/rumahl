//! Network configuration for the web settings.
//!
//! Reads the current connection and the persisted DHCP/static choice, and
//! forwards changes to the privileged host-config broker. The platform never
//! touches the interface or the network configuration files itself.

use crate::network_status::{self, NetworkMode, NetworkSummary};
use crate::server::{administrator, authenticate, credential, error, secure_headers, valid_origin};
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
use std::sync::Arc;

const MAX_DNS: usize = 3;
const MAX_ADDRESS: usize = 64;
const MAX_INTERFACE: usize = 15;

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new().route(
        "/api/v1/shell/network",
        get(get_network)
            .put(set_network)
            .layer(DefaultBodyLimit::max(4096)),
    )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SetRequest {
    interface: String,
    mode: String,
    address: Option<String>,
    gateway: Option<String>,
    dns: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Observed {
    addresses: Vec<String>,
    gateway: Option<String>,
    dns: Vec<String>,
    mode: &'static str,
}

impl From<NetworkSummary> for Observed {
    fn from(summary: NetworkSummary) -> Self {
        Self {
            addresses: summary.addresses,
            gateway: summary.gateway,
            dns: summary.dns,
            mode: match summary.mode {
                NetworkMode::Automatic => "automatic",
                NetworkMode::SelfAssigned => "self-assigned",
                NetworkMode::None => "none",
            },
        }
    }
}

fn json_response(value: Value) -> Response {
    let mut response = axum::Json(value).into_response();
    secure_headers(&mut response);
    response
}

fn state_payload(
    available: bool,
    config: Option<Value>,
    interfaces: Vec<String>,
    observed: Observed,
    administrator: bool,
    applying: bool,
) -> Value {
    json!({
        "networkVersion": 1,
        "available": available,
        "config": config,
        "interfaces": interfaces,
        "observed": observed,
        "administrator": administrator,
        "applying": applying,
    })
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

async fn get_network(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let identity = match session_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    let observed = tokio::task::spawn_blocking(network_status::summary)
        .await
        .map(Observed::from)
        .unwrap_or_else(|_| Observed {
            addresses: Vec::new(),
            gateway: None,
            dns: Vec::new(),
            mode: "none",
        });
    let admin = administrator(&state, identity.user_id).await;
    match tokio::task::spawn_blocking(|| crate::host_config::request(&json!({"op": "network"})))
        .await
    {
        Ok(Ok(value)) if value.get("ok").and_then(Value::as_bool) == Some(true) => {
            let config = value.get("config").cloned();
            let interfaces = value
                .get("interfaces")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            json_response(state_payload(
                true, config, interfaces, observed, admin, false,
            ))
        }
        _ => json_response(state_payload(
            false,
            None,
            Vec::new(),
            observed,
            admin,
            false,
        )),
    }
}

async fn set_network(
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
    let Ok(request) = serde_json::from_slice::<SetRequest>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    if request.interface.len() > MAX_INTERFACE
        || request
            .address
            .as_deref()
            .is_some_and(|value| value.len() > MAX_ADDRESS)
        || request
            .gateway
            .as_deref()
            .is_some_and(|value| value.len() > MAX_ADDRESS)
        || request.dns.as_ref().is_some_and(|values| {
            values.len() > MAX_DNS || values.iter().any(|value| value.len() > MAX_ADDRESS)
        })
    {
        return error(StatusCode::BAD_REQUEST);
    }
    let mut payload = json!({
        "op": "network-set",
        "interface": request.interface,
        "mode": request.mode,
    });
    if let Some(address) = request.address {
        payload["address"] = Value::String(address);
    }
    if let Some(gateway) = request.gateway {
        payload["gateway"] = Value::String(gateway);
    }
    if let Some(dns) = request.dns {
        payload["dns"] = Value::Array(dns.into_iter().map(Value::String).collect());
    }
    let result = tokio::task::spawn_blocking(move || crate::host_config::request(&payload)).await;
    let observed = tokio::task::spawn_blocking(network_status::summary)
        .await
        .map(Observed::from)
        .unwrap_or(Observed {
            addresses: Vec::new(),
            gateway: None,
            dns: Vec::new(),
            mode: "none",
        });
    match result {
        Ok(Ok(value)) if value.get("ok").and_then(Value::as_bool) == Some(true) => {
            crate::server::record_audit(
                &state,
                rumahl_core::AuditActor::User(identity.user_id),
                rumahl_core::AuditAction::Maintenance,
                rumahl_core::AuditOutcome::Success,
                Some("network-config"),
            );
            let config = value.get("config").cloned();
            let interfaces = value
                .get("interfaces")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            json_response(state_payload(
                true, config, interfaces, observed, true, true,
            ))
        }
        Ok(Ok(value)) => {
            crate::server::record_audit(
                &state,
                rumahl_core::AuditActor::User(identity.user_id),
                rumahl_core::AuditAction::Maintenance,
                rumahl_core::AuditOutcome::Denied,
                Some("network-config"),
            );
            let code = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("invalid-request");
            let mut response = axum::Json(json!({ "error": code })).into_response();
            *response.status_mut() = StatusCode::BAD_REQUEST;
            secure_headers(&mut response);
            response
        }
        _ => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observed_modes_are_stable_codes() {
        let summary = NetworkSummary {
            addresses: vec!["169.254.7.1".to_owned()],
            gateway: None,
            dns: Vec::new(),
            mode: NetworkMode::SelfAssigned,
        };
        let observed = Observed::from(summary);
        assert_eq!(observed.mode, "self-assigned");
        assert_eq!(observed.addresses, vec!["169.254.7.1"]);
    }

    #[test]
    fn set_request_rejects_unknown_fields_and_bounds_the_list() {
        let ok: SetRequest = serde_json::from_str(
            r#"{"interface":"eth0","mode":"static","address":"192.168.1.50/24","gateway":"192.168.1.1","dns":["1.1.1.1"]}"#,
        )
        .unwrap();
        assert_eq!(ok.mode, "static");
        assert!(
            serde_json::from_str::<SetRequest>(r#"{"interface":"eth0","mode":"dhcp","extra":1}"#)
                .is_err()
        );
        assert!(
            serde_json::from_str::<SetRequest>(
                r#"{"interface":"eth0","mode":"static","dns":["1","2","3","4"]}"#
            )
            .is_ok()
        );
    }
}
