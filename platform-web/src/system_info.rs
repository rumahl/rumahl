//! Read-only system information for rumahl OS Settings (Hardware, System).
//!
//! This endpoint belongs to the normal signed-in shell session and is
//! independent of the standalone recovery environment (RRE). It reuses the
//! best-effort host probes but exposes only OS-scoped fields: no recovery
//! headers and no machine identity.

use crate::GatewayState;
use axum::{
    Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new()
        .route("/api/v1/shell/system", get(info))
        .route("/api/v1/shell/system/network-test", post(network_test))
        .route("/api/v1/shell/system/storage", get(storage_overview))
        .route("/api/v1/shell/system/power", post(power))
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn read_cpu_model() -> Option<String> {
    let text = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        if matches!(key, "model name" | "Hardware" | "Processor") {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value.chars().take(160).collect());
            }
        }
    }
    None
}

fn read_memory() -> (Option<u64>, Option<u64>, Option<u64>, Option<u64>) {
    let Ok(text) = std::fs::read_to_string("/proc/meminfo") else {
        return (None, None, None, None);
    };
    let mut total_kb = None;
    let mut available_kb = None;
    let mut swap_total_kb = None;
    let mut swap_free_kb = None;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        match parts.next() {
            Some("MemTotal:") => {
                total_kb = parts.next().and_then(|value| value.parse::<u64>().ok())
            }
            Some("MemAvailable:") => {
                available_kb = parts.next().and_then(|value| value.parse::<u64>().ok())
            }
            Some("SwapTotal:") => {
                swap_total_kb = parts.next().and_then(|value| value.parse::<u64>().ok())
            }
            Some("SwapFree:") => {
                swap_free_kb = parts.next().and_then(|value| value.parse::<u64>().ok())
            }
            _ => {}
        }
    }
    let Some(total_kb) = total_kb.filter(|value| *value > 0) else {
        return (None, None, None, None);
    };
    let total = total_kb.saturating_mul(1024);
    let available = available_kb.unwrap_or(0).saturating_mul(1024);
    let swap_total = swap_total_kb
        .map(|value| value.saturating_mul(1024))
        .filter(|value| *value > 0);
    let swap_used = swap_total
        .map(|total| total.saturating_sub(swap_free_kb.unwrap_or(0).saturating_mul(1024)));
    (
        Some(total),
        Some(total.saturating_sub(available)),
        swap_total,
        swap_used,
    )
}

fn storage_value() -> Value {
    let mut value =
        serde_json::to_value(crate::sensors::read_storage()).unwrap_or_else(|_| json!({}));
    if let Some(object) = value.as_object_mut() {
        object.remove("recoveryVersion");
    }
    value
}

fn attached_disks() -> Vec<crate::sensors::DiskDevice> {
    crate::sensors::read_disks()
        .into_iter()
        .filter(|disk| {
            !disk.name.starts_with("loop")
                && !disk.name.starts_with("ram")
                && !disk.name.starts_with("zram")
                && !disk.name.starts_with("fd")
        })
        .collect()
}

fn read_trim(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn interface_kind(name: &str, base: &Path) -> &'static str {
    const VIRTUAL_PREFIXES: &[&str] = &[
        "docker",
        "br-",
        "veth",
        "virbr",
        "tap",
        "tun",
        "tailscale",
        "wg",
        "zt",
        "dummy",
        "sit",
        "ip6tnl",
        "gre",
        "vxlan",
        "bond",
    ];
    if base.join("wireless").exists() || base.join("phy80211").exists() || name.starts_with("wl") {
        "wifi"
    } else if base.join("device").exists()
        && !VIRTUAL_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
    {
        "ethernet"
    } else if VIRTUAL_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
        || !base.join("device").exists()
    {
        "virtual"
    } else {
        "network"
    }
}

fn interface_details(name: &str) -> Value {
    let base = Path::new("/sys/class/net").join(name);
    let mtu = read_trim(&base.join("mtu")).and_then(|value| value.parse::<u64>().ok());
    let speed_mbps = read_trim(&base.join("speed"))
        .and_then(|value| value.parse::<i64>().ok())
        .filter(|value| *value > 0)
        .map(|value| value as u64);
    let rx_bytes =
        read_trim(&base.join("statistics/rx_bytes")).and_then(|value| value.parse::<u64>().ok());
    let tx_bytes =
        read_trim(&base.join("statistics/tx_bytes")).and_then(|value| value.parse::<u64>().ok());
    json!({
        "kind": interface_kind(name, &base),
        "mtu": mtu,
        "speedMbps": speed_mbps,
        "rxBytes": rx_bytes,
        "txBytes": tx_bytes,
    })
}

fn read_dns_search() -> Vec<String> {
    let Ok(text) = std::fs::read_to_string("/etc/resolv.conf") else {
        return Vec::new();
    };
    let mut domains: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let rest = line
            .strip_prefix("search ")
            .or_else(|| line.strip_prefix("domain "));
        let Some(rest) = rest else { continue };
        for domain in rest.split_whitespace() {
            if !domain.is_empty()
                && domain.len() <= 253
                && !domains.iter().any(|entry| entry == domain)
                && domains.len() < 16
            {
                domains.push(domain.to_owned());
            }
        }
    }
    domains
}

fn network_value() -> Value {
    let source = crate::recovery_tools::read_network();
    let interfaces: Vec<Value> = source
        .get("interfaces")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .map(|entry| {
                    let name = entry
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let mut value = entry.clone();
                    if let Some(object) = value.as_object_mut()
                        && let Some(details) = interface_details(name).as_object()
                    {
                        for (key, field) in details {
                            object.insert(key.clone(), field.clone());
                        }
                    }
                    value
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "hostname": source.get("hostname").cloned().unwrap_or(Value::Null),
        "interfaces": interfaces,
        "gateway": source.get("gateway").cloned().unwrap_or(Value::Null),
        "dns": source.get("dns").cloned().unwrap_or_else(|| json!([])),
        "dnsSearch": read_dns_search(),
        "level": source.get("level").cloned().unwrap_or_else(|| json!("information")),
    })
}

/// The Settings "System" data: server hardware and resources, network and
/// connectivity configuration, storage and OS identification.
pub(crate) fn snapshot() -> Value {
    let sensors =
        serde_json::to_value(crate::sensors::read_sensors()).unwrap_or_else(|_| json!({}));
    let system = crate::recovery_tools::read_system();
    let os_release = system
        .get("osRelease")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let build = system.get("build").cloned().unwrap_or(Value::Null);
    let kernel = system.get("kernel").cloned().unwrap_or(Value::Null);
    let (memory_total, memory_used, swap_total, swap_used) = read_memory();
    json!({
        "systemInfoVersion": 1,
        "at": now_seconds(),
        "hardware": {
            "sensors": sensors,
            "cpuModel": read_cpu_model(),
            "memoryTotal": memory_total,
            "memoryUsed": memory_used,
            "swapTotal": swap_total,
            "swapUsed": swap_used,
            "disks": attached_disks(),
        },
        "system": {
            "network": network_value(),
            "storage": storage_value(),
            "os": {
                "version": crate::system_updates::installed_version(),
                "osRelease": os_release,
                "build": build,
                "kernel": kernel,
            },
        },
    })
}

fn storage_detail(
    identity: crate::ShellIdentity,
    files: Option<Arc<dyn rumahl_core::PersonalFiles>>,
    policies: Option<Arc<dyn crate::PolicyEngine>>,
    apps: Option<Arc<crate::AppAccess>>,
) -> Value {
    let personal_quota = policies
        .as_ref()
        .map_or(rumahl_core::DEFAULT_PERSONAL_QUOTA_BYTES, |engine| {
            engine.personal_file_quota(identity.user_id)
        });
    let personal_quota = if personal_quota >= rumahl_core::UNLIMITED_QUOTA_BYTES {
        0
    } else {
        personal_quota
    };
    let personal_used = files.and_then(|repo| repo.usage(identity.user_id).ok());
    let app_quota = policies
        .as_ref()
        .map_or(rumahl_core::DEFAULT_APP_STORAGE_QUOTA_BYTES, |engine| {
            engine.app_storage_quota()
        });
    let app_quota = if app_quota >= rumahl_core::UNLIMITED_QUOTA_BYTES {
        0
    } else {
        app_quota
    };
    let mut app_rows: Vec<Value> = Vec::new();
    if let Some(apps) = apps
        && let Ok(catalog) = apps.catalog(identity)
    {
        for app in catalog.into_iter().take(256) {
            let installation = app.installation_id.to_string();
            let info = apps.app_storage(identity, &app.id, &installation).ok();
            app_rows.push(json!({
                "id": app.id,
                "installationId": installation,
                "title": app.title,
                "usedBytes": info.map(|value| value.used_bytes),
                "quotaBytes": info.map(|value| value.quota_bytes).unwrap_or(app_quota),
                "system": app.system,
            }));
        }
    }
    app_rows.sort_by(|left, right| {
        let used = |value: &Value| value["usedBytes"].as_u64().unwrap_or(0);
        used(right).cmp(&used(left)).then_with(|| {
            left["title"]
                .as_str()
                .unwrap_or("")
                .cmp(right["title"].as_str().unwrap_or(""))
        })
    });
    json!({
        "storageInfoVersion": 1,
        "at": now_seconds(),
        "root": storage_value(),
        "disks": attached_disks(),
        "personal": { "usedBytes": personal_used, "quotaBytes": personal_quota },
        "apps": app_rows,
        "appQuotaBytes": app_quota,
    })
}

async fn identity_of(
    state: &Arc<GatewayState>,
    headers: &HeaderMap,
) -> Result<crate::ShellIdentity, Response> {
    let token = crate::server::credential(headers)
        .map_err(|_| crate::server::error(StatusCode::UNAUTHORIZED))?;
    crate::server::authenticate(state, &token)
        .await
        .map_err(|value| {
            crate::server::error(match value {
                crate::ShellBackendError::Unauthorized => StatusCode::UNAUTHORIZED,
                crate::ShellBackendError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            })
        })
}

async fn info(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if let Err(response) = crate::preferences::user(&state, &headers).await {
        return response;
    }
    let data = tokio::task::spawn_blocking(snapshot).await.unwrap_or_else(|_| {
        json!({
            "systemInfoVersion": 1,
            "at": now_seconds(),
            "hardware": { "sensors": {}, "cpuModel": null, "memoryTotal": null, "memoryUsed": null, "disks": [] },
            "system": {
                "network": { "hostname": null, "interfaces": [], "gateway": null, "dns": [], "dnsSearch": [], "level": "information" },
                "storage": {},
                "os": { "version": crate::system_updates::installed_version(), "osRelease": {}, "build": null, "kernel": null },
            },
        })
    });
    let mut response = axum::Json(data).into_response();
    crate::server::secure_headers(&mut response);
    response
}

async fn network_test(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if !state.config.accepts_origin(&headers) {
        return crate::server::error(StatusCode::FORBIDDEN);
    }
    if let Err(response) = crate::preferences::user(&state, &headers).await {
        return response;
    }
    let result = tokio::task::spawn_blocking(crate::recovery_tools::run_network_test)
        .await
        .unwrap_or_else(|_| json!({ "ok": false, "at": now_seconds(), "checks": [] }));
    let data = json!({
        "ok": result.get("ok").cloned().unwrap_or(json!(false)),
        "at": result.get("at").cloned().unwrap_or_else(|| json!(now_seconds())),
        "checks": result.get("checks").cloned().unwrap_or(json!([])),
    });
    let mut response = axum::Json(data).into_response();
    crate::server::secure_headers(&mut response);
    response
}

async fn storage_overview(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let identity = match identity_of(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    let files = state.files.clone();
    let policies = state.policies.clone();
    let apps = state.apps.clone();
    let data = tokio::task::spawn_blocking(move || storage_detail(identity, files, policies, apps))
        .await
        .unwrap_or_else(|_| {
            json!({
                "storageInfoVersion": 1,
                "at": now_seconds(),
                "root": {},
                "disks": [],
                "personal": { "usedBytes": null, "quotaBytes": 0 },
                "apps": [],
                "appQuotaBytes": 0,
            })
        });
    let mut response = axum::Json(data).into_response();
    crate::server::secure_headers(&mut response);
    response
}

/// Restarts or powers off the real device through the privileged host broker.
/// Only administrators may stop the whole operating system; the broker records
/// the lifecycle intent so clients can show restart vs. power-off correctly.
async fn power(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return crate::server::error(StatusCode::FORBIDDEN);
    }
    if body.len() > 256 {
        return crate::server::error(StatusCode::PAYLOAD_TOO_LARGE);
    }
    if headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return crate::server::error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let user = match crate::preferences::user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let Some(admin) = state.admin.clone() else {
        return crate::server::error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let role = match tokio::task::spawn_blocking(move || admin.role(user)).await {
        Ok(Ok(role)) => role,
        Ok(Err(_)) => return crate::server::error(StatusCode::SERVICE_UNAVAILABLE),
        Err(_) => return crate::server::error(StatusCode::SERVICE_UNAVAILABLE),
    };
    if !role.is_administrator() {
        crate::server::record_audit(
            &state,
            rumahl_core::AuditActor::User(user),
            rumahl_core::AuditAction::Maintenance,
            rumahl_core::AuditOutcome::Denied,
            Some("system-power"),
        );
        return crate::server::error(StatusCode::FORBIDDEN);
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return crate::server::error(StatusCode::BAD_REQUEST);
    };
    let Some(object) = value.as_object() else {
        return crate::server::error(StatusCode::BAD_REQUEST);
    };
    if object.len() != 1 || !object.contains_key("action") {
        return crate::server::error(StatusCode::BAD_REQUEST);
    }
    let action = match object.get("action").and_then(serde_json::Value::as_str) {
        Some("restart") => "restart",
        Some("shutdown") => "shutdown",
        _ => return crate::server::error(StatusCode::BAD_REQUEST),
    };
    let payload = serde_json::json!({
        "op": if action == "restart" { "system-reboot" } else { "system-poweroff" },
    });
    let result = tokio::task::spawn_blocking(move || crate::host_config::request(&payload)).await;
    let ok = matches!(
        &result,
        Ok(Ok(value)) if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true)
    );
    crate::server::record_audit(
        &state,
        rumahl_core::AuditActor::User(user),
        rumahl_core::AuditAction::Maintenance,
        if ok {
            rumahl_core::AuditOutcome::Success
        } else {
            rumahl_core::AuditOutcome::Denied
        },
        Some(if action == "restart" {
            "system-restart"
        } else {
            "system-shutdown"
        }),
    );
    if ok {
        // Notify every connected browser before systemd tears the services
        // down, so the transition to the restart/shutdown screen is immediate
        // even if the response or WebSocket is cut off moments later.
        use rumahl_ui_contracts::{ShellEvent, SystemState};
        state
            .events
            .publish_all(ShellEvent::system_lifecycle(if action == "shutdown" {
                SystemState::ShuttingDown
            } else {
                SystemState::Restarting
            }));
        let mut response = (
            StatusCode::ACCEPTED,
            axum::Json(serde_json::json!({
                "powerVersion": 1,
                "ok": true,
                "action": action,
            })),
        )
            .into_response();
        crate::server::secure_headers(&mut response);
        return response;
    }
    match result {
        Ok(Ok(_)) => crate::server::error(StatusCode::BAD_GATEWAY),
        Ok(Err(crate::host_config::HostConfigError::Unavailable)) | Err(_) => {
            crate::server::error(StatusCode::SERVICE_UNAVAILABLE)
        }
        Ok(Err(crate::host_config::HostConfigError::Protocol)) => {
            crate::server::error(StatusCode::BAD_GATEWAY)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_snapshot_contains_hardware_and_system_without_recovery_fields() {
        let value = snapshot();
        assert_eq!(value["systemInfoVersion"], 1);
        assert!(value["hardware"]["sensors"].is_object());
        assert!(value["hardware"]["disks"].is_array());
        assert!(value["system"]["network"]["interfaces"].is_array());
        assert!(value["system"]["network"]["dnsSearch"].is_array());
        assert!(value["system"]["storage"].is_object());
        assert!(value["system"]["os"]["osRelease"].is_object());
        assert!(value["system"]["os"]["version"].is_string());
        let text = value.to_string();
        assert!(!text.contains("recoveryVersion"));
        assert!(!text.contains("machineId"));
    }

    #[test]
    fn cpu_model_is_trimmed_and_bounded() {
        if let Some(model) = read_cpu_model() {
            assert!(!model.is_empty());
            assert!(model.chars().count() <= 160);
            assert_eq!(model, model.trim());
        }
    }
}
