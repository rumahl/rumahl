use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{OriginalUri, Path as UrlPath, Query, State};
use axum::http::header::{
    ACCEPT, CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, COOKIE, ORIGIN, SET_COOKIE,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use base64::Engine as _;
use futures_util::SinkExt;
use futures_util::stream::{self, StreamExt as _};
use http_body_util::{BodyExt, Full, Limited};
use hyper::client::conn::http1;
use hyper::{Request, StatusCode as UpstreamStatus};
use hyper_util::rt::TokioIo;
use rand::Rng;
use rumahl_core::{BrowserProfileId, InstallationId, MAX_APP_SETTINGS, UserId};
use rumahl_ui_contracts::{ExtensionContribution, ShellEvent, ShellSnapshot};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite;
use url::{Host as UrlHost, Url};
use zeroize::Zeroizing;

use crate::backend::{ShellBackend, ShellBackendError, ShellIdentity};
use crate::events::{ShellEventMessage, ShellEventSource};
use crate::oidc;
use crate::ssr;
use crate::streams::{
    StreamAccess, StreamEndpoint, StreamProviderError, StreamWindowAction, StreamWindowState,
    frame_path,
};

const SESSION_COOKIE: &str = "__Host-rumahl_session";
const SESSION_COOKIE_HTTP: &str = "rumahl_session";
const MAX_COOKIE_BYTES: usize = 4096;
const STREAM_COOKIE: &str = "__Secure-rumahl_stream";
const STREAM_COOKIE_HTTP: &str = "rumahl_stream";

/// The protocol the browser used to reach nginx. The gateway only listens on
/// a local Unix socket; nginx overwrites this header for every request, so it
/// cannot be spoofed by a browser. Direct test/router calls default to HTTPS.
pub(crate) fn request_scheme(headers: &HeaderMap) -> &'static str {
    headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(|value| value.trim().to_ascii_lowercase())
        .map(|value| if value == "http" { "http" } else { "https" })
        .unwrap_or("https")
}

pub(crate) fn session_cookie_header(token: &str, lifetime: u64, headers: &HeaderMap) -> String {
    if request_scheme(headers) == "http" {
        format!("{SESSION_COOKIE_HTTP}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={lifetime}")
    } else {
        format!(
            "{SESSION_COOKIE}={token}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age={lifetime}"
        )
    }
}

pub(crate) fn clear_session_cookie_header(headers: &HeaderMap) -> String {
    if request_scheme(headers) == "http" {
        format!("{SESSION_COOKIE_HTTP}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0")
    } else {
        format!("{SESSION_COOKIE}=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0")
    }
}

pub(crate) fn stale_session_cookie_header(headers: &HeaderMap) -> String {
    if request_scheme(headers) == "http" {
        format!("{SESSION_COOKIE}=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0")
    } else {
        format!("{SESSION_COOKIE_HTTP}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0")
    }
}
/// Non-credential browser-profile namespace, mirrored into a cookie so the
/// server can render the device-scoped workspace on the first paint.
const DEVICE_COOKIE: &str = "rumahl_device";
// The engine's own HTML sets its initialization flag and credential scrub in
// inline scripts. Blocking them lets the client initialize twice: once from the
// bundle and once from its core, and the duplicate socket supersedes itself.
const STREAM_FRAME_CSP: &str = "default-src 'self'; script-src 'self' 'unsafe-inline' blob:; worker-src 'self' blob:; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; connect-src 'self' ws: wss:; frame-ancestors 'self'; base-uri 'none'; object-src 'none'";

/// App routing owns this decision. The gateway verifies the resolved URL again
/// before exposing it to a browser or including its origin in the SSR CSP.
pub trait WidgetFrameResolver: Send + Sync + 'static {
    fn resolve(&self, user_id: UserId, contribution_id: &str, entrypoint: &str) -> Option<String>;
}

#[derive(Clone)]
pub struct GatewayConfig {
    /// Canonical origin used for generated URLs, CSP and OIDC redirects.
    pub public_origin: Url,
    /// Every origin accepted for Host/Origin checks. The first entry is always
    /// `public_origin`; deployment configuration and detected device addresses
    /// add further entries.
    pub allowed_origins: Vec<Url>,
    pub ssr_socket: PathBuf,
    /// Live allowlist files maintained by rumahl-hosts.sh. They let the
    /// gateway accept an address or setup hostname that appeared after the
    /// platform service started (for example DHCP after a setup restart).
    dynamic_hosts_file: Option<PathBuf>,
    dynamic_ips_file: Option<PathBuf>,
}

#[derive(Debug)]
pub enum GatewayError {
    InvalidOrigin,
    InvalidSocketPath,
    Io(std::io::Error),
}

impl GatewayConfig {
    pub fn new(public_origin: &str, ssr_socket: impl Into<PathBuf>) -> Result<Self, GatewayError> {
        let origin = parse_origin(public_origin)?;
        let ssr_socket = ssr_socket.into();
        if !ssr_socket.is_absolute() {
            return Err(GatewayError::InvalidSocketPath);
        }
        Ok(Self {
            public_origin: origin.clone(),
            allowed_origins: vec![origin],
            ssr_socket,
            dynamic_hosts_file: None,
            dynamic_ips_file: None,
        })
    }

    /// Watches the live host/address files published by rumahl-hosts.sh.
    pub fn set_dynamic_host_sources(&mut self, hosts: impl Into<PathBuf>, ips: impl Into<PathBuf>) {
        self.dynamic_hosts_file = Some(hosts.into());
        self.dynamic_ips_file = Some(ips.into());
    }

    fn dynamic_authorities(&self) -> Vec<String> {
        let mut authorities = Vec::new();
        if let Some(path) = &self.dynamic_hosts_file
            && let Ok(text) = std::fs::read_to_string(path)
        {
            for line in text.lines() {
                let value = line.trim();
                if !value.is_empty() {
                    authorities.push(value.to_ascii_lowercase());
                }
            }
        }
        if let Some(path) = &self.dynamic_ips_file
            && let Ok(text) = std::fs::read_to_string(path)
        {
            for line in text.lines() {
                let Ok(ip) = line.trim().parse::<std::net::IpAddr>() else {
                    continue;
                };
                let authority = match ip {
                    std::net::IpAddr::V4(ip) => ip.to_string(),
                    std::net::IpAddr::V6(ip) => format!("[{ip}]"),
                };
                authorities.push(authority);
            }
        }
        authorities
    }

    /// Matches a Host authority (optionally with a port) against the static
    /// allowlist and the live hosts/address files.
    pub fn accepts_authority(&self, authority: &str) -> bool {
        let host = strip_authority_port(authority).to_ascii_lowercase();
        if self
            .allowed_origins
            .iter()
            .any(|origin| match origin.host() {
                Some(UrlHost::Ipv6(ip)) => format!("[{ip}]").eq_ignore_ascii_case(&host),
                Some(allowed_host) => allowed_host.to_string().eq_ignore_ascii_case(&host),
                None => false,
            })
        {
            return true;
        }
        self.dynamic_authorities()
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(&host))
    }

    /// Accepts additional canonical HTTP or HTTPS origins (configured hosts
    /// and device addresses). Duplicates are ignored.
    pub fn add_allowed_origins(
        &mut self,
        origins: impl IntoIterator<Item = String>,
    ) -> Result<(), GatewayError> {
        for value in origins {
            let origin = parse_any_origin(&value)?;
            if !self.allowed_origins.contains(&origin) {
                self.allowed_origins.push(origin);
            }
        }
        Ok(())
    }

    /// True when the request carries exactly one Origin header and it is one of
    /// the accepted origins.
    pub fn accepts_origin(&self, headers: &HeaderMap) -> bool {
        if self
            .allowed_origins
            .iter()
            .any(|origin| valid_origin(headers, origin))
        {
            return true;
        }
        if headers.get_all(ORIGIN).iter().count() != 1 {
            return false;
        }
        let Some(raw) = headers.get(ORIGIN).and_then(|value| value.to_str().ok()) else {
            return false;
        };
        let Ok(origin) = Url::parse(raw) else {
            return false;
        };
        if origin.origin().ascii_serialization() != raw
            || !matches!(origin.scheme(), "https" | "http")
            || origin.port() != self.public_origin.port()
            || origin.username() != ""
            || origin.password().is_some()
            || origin.query().is_some()
            || origin.fragment().is_some()
        {
            return false;
        }
        let Some(host) = origin.host() else {
            return false;
        };
        let authority = match host {
            UrlHost::Ipv6(ip) => format!("[{ip}]"),
            UrlHost::Ipv4(ip) => ip.to_string(),
            UrlHost::Domain(domain) => domain.to_ascii_lowercase(),
        };
        self.accepts_authority(&authority)
    }
}

fn strip_authority_port(authority: &str) -> &str {
    if authority.starts_with('[')
        && let Some(end) = authority.find(']')
    {
        return &authority[..=end];
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') && port.parse::<u16>().is_ok() => host,
        _ => authority,
    }
}

fn parse_origin(value: &str) -> Result<Url, GatewayError> {
    let origin = parse_any_origin(value)?;
    if origin.scheme() != "https" {
        return Err(GatewayError::InvalidOrigin);
    }
    Ok(origin)
}

fn parse_any_origin(value: &str) -> Result<Url, GatewayError> {
    let origin = Url::parse(value).map_err(|_| GatewayError::InvalidOrigin)?;
    if !matches!(origin.scheme(), "https" | "http")
        || origin.host_str().is_none()
        || origin.username() != ""
        || origin.password().is_some()
        || origin.path() != "/"
        || origin.query().is_some()
        || origin.fragment().is_some()
        || origin.origin().ascii_serialization() != value
    {
        return Err(GatewayError::InvalidOrigin);
    }
    Ok(origin)
}

pub struct GatewayState {
    pub config: GatewayConfig,
    pub backend: Arc<dyn ShellBackend>,
    pub events: Arc<dyn ShellEventSource>,
    /// Authoritative state for long-running app actions (install, update,
    /// uninstall, start, stop), pushed over the shell event socket.
    pub app_operations: Arc<crate::AppOperationManager>,
    pub widgets: Arc<dyn WidgetFrameResolver>,
    /// None keeps core Shell and recovery paths available without an engine.
    pub streams: Option<Arc<StreamAccess>>,
    pub apps: Option<Arc<crate::AppAccess>>,
    pub files: Option<Arc<dyn rumahl_core::PersonalFiles>>,
    pub workspace: Option<Arc<dyn rumahl_core::WorkspaceRepository>>,
    pub preferences: Option<Arc<dyn rumahl_core::ShellPreferencesRepository>>,
    /// Exposure-mode policy; None keeps the guided default.
    pub os_mode: Option<Arc<dyn rumahl_core::OsModeRepository>>,
    /// Administrative policies (device, group, user). None keeps the
    /// catalog defaults from the built-in engine.
    pub policies: Option<Arc<dyn crate::PolicyEngine>>,
    /// Real host roots the explorer may browse; None disables them.
    pub host_files: Option<Arc<dyn crate::HostFiles>>,
    /// OS-owned severe-weather warning store; None disables that API.
    pub weather_warnings: Option<Arc<dyn rumahl_core::WeatherWarningRepository>>,
    /// None leaves the Shell and recovery routes usable while OIDC is offline.
    pub oidc: Option<Arc<dyn oidc::OidcGateway>>,
    pub browser_sessions: Option<Arc<dyn crate::BrowserSessions>>,
    /// None disables account administration without disabling the shell.
    pub admin: Option<Arc<dyn crate::Administration>>,
    pub login_slots: Arc<tokio::sync::Semaphore>,
    /// Central append-only audit log; None disables auditing without disabling the shell.
    pub audit: Option<Arc<dyn rumahl_core::AuditLog>>,
    /// State directory for recovery settings/diagnostics; None disables them.
    pub state_dir: Option<std::path::PathBuf>,
    /// Independent recovery password/session configuration. None keeps the
    /// legacy signed-in-user session path used by embedded tests.
    pub recovery_auth: Option<Arc<crate::RecoveryAuth>>,
    /// Startup-captured, display-safe platform configuration; None disables
    /// the extended config view.
    pub platform_config: Option<Arc<crate::PlatformConfig>>,
    /// First-run setup service; None keeps existing sign-in behavior.
    pub device_setup: Option<Arc<dyn crate::DeviceSetup>>,
}

/// Current wall-clock time as an audit timestamp.
fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Best-effort central audit record. Auditing must never fail a request.
pub(crate) fn record_audit(
    state: &GatewayState,
    actor: rumahl_core::AuditActor,
    action: rumahl_core::AuditAction,
    outcome: rumahl_core::AuditOutcome,
    target: Option<&str>,
) {
    let Some(audit) = &state.audit else { return };
    let at = rumahl_core::UnixTimestamp::from_seconds(now_seconds());
    let event = match target {
        Some(target) => {
            let base = rumahl_core::NewAuditEvent::new(at, actor.clone(), action, outcome);
            base.with_target(target.to_owned())
                .unwrap_or_else(|_| rumahl_core::NewAuditEvent::new(at, actor, action, outcome))
        }
        None => rumahl_core::NewAuditEvent::new(at, actor, action, outcome),
    };
    let _ = audit.record(event);
}

/// Endpoints that maintain their own domain audit events or run in the
/// background (stream grants, launch renewals, runtime controls) must not add
/// a generic "POST /api/..." activity row every few seconds.
fn skip_activity_audit(path: &str) -> bool {
    path == "/api/v1/shell/report"
        || path == "/api/v1/recovery/restart"
        || path.starts_with("/api/v1/shell/streams/")
        || (path.starts_with("/api/v1/shell/apps/")
            && (path.ends_with("/launch")
                || path.ends_with("/runtime")
                || path.ends_with("/subapps")))
}

/// Bounds and sanitises an audit target to the storage limit (bytes, not
/// characters) and strips control characters.
fn bounded_audit_target(value: &str) -> String {
    let mut result = String::new();
    for character in value.chars() {
        if character.is_control() {
            continue;
        }
        if result.len() + character.len_utf8() > rumahl_core::MAX_TARGET_BYTES {
            break;
        }
        result.push(character);
    }
    result
}

fn app_access_error_reason(error: &crate::AppAccessError) -> String {
    let raw = match error {
        crate::AppAccessError::Action { code, detail, .. } => match detail {
            Some(detail) => format!("{code}: {detail}"),
            None => code.clone(),
        },
        crate::AppAccessError::Denied => "permission-denied".to_owned(),
        crate::AppAccessError::Unavailable => "app-service-unavailable".to_owned(),
        crate::AppAccessError::ConsentRequired => "consent-required".to_owned(),
        crate::AppAccessError::SystemComponentRequired {
            capability,
            component,
            min_version,
        } => match (component, min_version) {
            (Some(component), Some(version)) => {
                format!("{capability}: {component} >= {version}")
            }
            (Some(component), None) => format!("{capability}: {component}"),
            _ => capability.clone(),
        },
    };
    clean_audit_text(&raw, 180).unwrap_or_else(|| "unknown-error".to_owned())
}

fn app_failure_target(app_id: &str, error: &crate::AppAccessError) -> String {
    bounded_audit_target(&format!("{app_id} · {}", app_access_error_reason(error)))
}

/// Extracts a short, non-secret failure detail from an API error response.
fn api_error_summary(bytes: &[u8]) -> Option<String> {
    if bytes
        .iter()
        .find(|byte| !byte.is_ascii_whitespace())
        .is_some_and(|byte| *byte == b'<')
    {
        return None;
    }
    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes)
        && let Some(object) = value.as_object()
    {
        let code = object.get("code").and_then(serde_json::Value::as_str);
        let detail = object.get("detail").and_then(serde_json::Value::as_str);
        let error = object.get("error").and_then(serde_json::Value::as_str);
        let text = match (code, detail) {
            (Some(code), Some(detail)) if !detail.is_empty() => format!("{code}: {detail}"),
            (Some(code), _) => code.to_owned(),
            (None, Some(detail)) if !detail.is_empty() => detail.to_owned(),
            _ => error?.to_owned(),
        };
        if let Some(clean) = clean_audit_text(&text, 180) {
            return Some(clean);
        }
    }
    let text = String::from_utf8_lossy(bytes);
    clean_audit_text(text.trim(), 180)
}

fn launch_app_id_from_path(path: &str) -> Option<String> {
    let app_id = path
        .strip_prefix("/api/v1/shell/apps/")?
        .strip_suffix("/launch")?;
    (!app_id.is_empty()
        && app_id.len() <= 200
        && app_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')))
    .then(|| app_id.to_owned())
}

/// Records every state-changing API action in the central audit log, so the
/// activity monitor sees everything the OS does and not only named events.
/// Routine successful probe/renewal endpoints stay out of the log, but any
/// failed or denied request is always recorded with its status and error code.
/// Best-effort: auditing never changes the response.
async fn audit_activity(
    State(state): State<Arc<GatewayState>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    use axum::http::Method;
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let mutating = matches!(
        method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    );
    let token = if mutating {
        credential(request.headers()).ok()
    } else {
        None
    };
    let mut response = next.run(request).await;
    if mutating && path.starts_with("/api/v1/") {
        let skipped = skip_activity_audit(&path);
        let status = response.status();
        let success = status.is_success();
        if !skipped || !success {
            let mut detail = None;
            if !success {
                let (parts, body) = response.into_parts();
                let oversized = parts
                    .headers
                    .get(axum::http::header::CONTENT_LENGTH)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<u64>().ok())
                    .is_some_and(|length| length > 16 * 1024);
                if oversized {
                    response = Response::from_parts(parts, body);
                } else {
                    match axum::body::to_bytes(body, 16 * 1024).await {
                        Ok(bytes) => {
                            detail = api_error_summary(&bytes);
                            response = Response::from_parts(parts, Body::from(bytes));
                        }
                        Err(_) => {
                            response = Response::from_parts(parts, Body::empty());
                        }
                    }
                }
            }
            let actor = match token {
                Some(token) => match authenticate(&state, &token).await {
                    Ok(identity) => rumahl_core::AuditActor::User(identity.user_id),
                    Err(_) => rumahl_core::AuditActor::System,
                },
                None => rumahl_core::AuditActor::System,
            };
            let outcome = if success {
                rumahl_core::AuditOutcome::Success
            } else if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                rumahl_core::AuditOutcome::Denied
            } else {
                rumahl_core::AuditOutcome::Failure
            };
            if !success && let Some(app_id) = launch_app_id_from_path(&path) {
                let reason = match detail.as_deref() {
                    Some(detail) => format!("HTTP {}: {detail}", status.as_u16()),
                    None => format!("HTTP {}", status.as_u16()),
                };
                let target = bounded_audit_target(&format!("{app_id} · {reason}"));
                record_audit(
                    &state,
                    rumahl_core::AuditActor::App(app_id),
                    rumahl_core::AuditAction::AppLaunchFailed,
                    outcome,
                    Some(target.as_str()),
                );
            } else {
                let target = if success {
                    format!("{method} {path}")
                } else {
                    let base = format!("{method} {path} · HTTP {}", status.as_u16());
                    match detail.as_deref() {
                        Some(detail) => bounded_audit_target(&format!("{base} · {detail}")),
                        None => bounded_audit_target(&base),
                    }
                };
                record_audit(
                    &state,
                    actor,
                    rumahl_core::AuditAction::Activity,
                    outcome,
                    Some(target.as_str()),
                );
            }
            if success {
                state
                    .events
                    .publish_all(rumahl_ui_contracts::ShellEvent::state_changed());
            }
        }
    }
    response
}

pub fn router(state: GatewayState) -> Router {
    let state = Arc::new(state);
    crate::system_updates::start(state.clone());
    start_app_status_monitor(state.clone());
    Router::new()
        .route("/", get(shell))
        .fallback(shell_fallback)
        .route("/api/v1/shell/snapshot", get(snapshot))
        .route("/api/v1/device/addresses", get(device_addresses))
        .route("/api/v1/shell/apps", get(app_catalog))
        .route("/api/v1/shell/apps/status", get(app_statuses))
        .route(
            "/api/v1/shell/apps/{id}/launch",
            post(app_launch).layer(axum::extract::DefaultBodyLimit::max(1024)),
        )
        .route(
            "/api/v1/shell/apps/{id}/settings",
            get(app_settings)
                .put(update_app_settings)
                .layer(axum::extract::DefaultBodyLimit::max(256 * 1024)),
        )
        .route("/api/v1/shell/apps/{id}/data", get(app_data))
        .merge(crate::app_network::routes())
        .merge(crate::app_icons::routes())
        .merge(crate::app_logs::routes())
        .merge(crate::activity_journal::routes())
        .merge(crate::app_memory::routes())
        .route(
            "/api/v1/shell/apps/{id}",
            delete(app_uninstall).layer(axum::extract::DefaultBodyLimit::max(2048)),
        )
        .route("/api/v1/shell/apps/{id}/dependents", get(app_dependents))
        .route(
            "/api/v1/shell/apps/{id}/runtime",
            get(app_runtime_status).post(app_runtime_action),
        )
        .route(
            "/api/v1/shell/apps/import",
            post(app_import).layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .route("/api/v1/shell/apps/operations", get(app_operations_list))
        .route(
            "/api/v1/shell/apps/operations/{id}",
            get(app_operation_status),
        )
        .route(
            "/api/v1/shell/capabilities/invoke",
            post(capabilities_invoke).layer(axum::extract::DefaultBodyLimit::max(4096)),
        )
        .merge(crate::system_updates::routes())
        .merge(crate::store_updates::routes())
        .route("/api/v1/shell/events", get(events))
        .route("/api/v1/shell/widgets/{id}/frame", get(widget_frame))
        .route(
            "/api/v1/shell/surfaces/{id}/frame",
            post(surface_frame).layer(axum::extract::DefaultBodyLimit::max(2048)),
        )
        .route("/api/v1/shell/streams", get(stream_list))
        .route(
            "/api/v1/shell/runtime-notifications",
            get(runtime_notifications),
        )
        .route(
            "/api/v1/shell/runtime-notifications/{id}",
            post(remove_runtime_notification).layer(axum::extract::DefaultBodyLimit::max(256)),
        )
        .route("/api/v1/shell/apps/{id}/subapps", get(installed_subapps))
        .route("/api/v1/shell/streams/{id}/grant", post(stream_grant))
        .route(
            "/api/v1/shell/streams/{id}/file-picker",
            get(stream_file_picker)
                .post(stream_file_picker_reply)
                .layer(axum::extract::DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/v1/shell/streams/{id}/file-picker/share",
            post(begin_stream_file_share).layer(axum::extract::DefaultBodyLimit::max(1024)),
        )
        .route(
            "/api/v1/shell/streams/{id}/drag",
            post(stream_drag).layer(axum::extract::DefaultBodyLimit::max(2048)),
        )
        .route(
            "/api/v1/shell/streams/{id}/subapps",
            get(stream_subapps)
                .post(launch_stream_subapp)
                .layer(axum::extract::DefaultBodyLimit::max(1024)),
        )
        .route("/api/v1/shell/streams/{id}/intents", get(stream_intents))
        .route(
            "/api/v1/shell/streams/{id}/window-events",
            get(stream_window_events),
        )
        .route("/api/v1/shell/streams/{id}/windows", get(stream_windows))
        .route(
            "/api/v1/shell/streams/{id}/window-action",
            post(stream_window_action).layer(axum::extract::DefaultBodyLimit::max(2048)),
        )
        .route(
            "/api/v1/shell/streams/{id}/api/websockets",
            get(stream_socket),
        )
        .route(
            "/api/v1/shell/streams/{id}/api/webrtc/signaling",
            get(stream_signaling_socket),
        )
        .route(
            "/api/v1/shell/streams/{id}/api/webrtc/signaling/",
            get(stream_signaling_socket),
        )
        .route("/api/v1/shell/streams/{id}/api/status", get(stream_status))
        .route("/api/v1/shell/streams/{id}/api/turn", get(stream_turn))
        .route("/api/v1/shell/processes", get(shell_processes))
        .route(
            "/api/v1/shell/processes/action",
            post(shell_process_action).layer(axum::extract::DefaultBodyLimit::max(4096)),
        )
        .route("/api/v1/shell/health", get(shell_health))
        .route("/api/v1/shell/streams/{id}/", get(stream_root))
        .route("/api/v1/shell/streams/{id}/{*tail}", get(stream_asset))
        .route("/recovery", get(recovery))
        .route("/recovery.js", get(recovery_script))
        .route(
            "/api/v1/recovery/terminal/session",
            get(crate::terminal::recovery_session),
        )
        .route(
            "/api/v1/recovery/auth",
            get(recovery_auth_status).post(recovery_auth_login),
        )
        .route("/api/v1/recovery/lock", post(recovery_lock))
        .route("/api/v1/recovery/status", get(recovery_status))
        .route("/api/v1/recovery/apps", get(recovery_apps))
        .route(
            "/api/v1/recovery/apps/{id}/runtime",
            get(recovery_app_runtime).post(recovery_app_runtime_action),
        )
        .route("/api/v1/recovery/audit", get(recovery_audit))
        .route("/api/v1/recovery/components", get(recovery_components))
        .route("/api/v1/recovery/sensors", get(recovery_sensors))
        .route("/api/v1/recovery/storage", get(recovery_storage))
        .route("/api/v1/recovery/disks", get(recovery_disks))
        .route("/api/v1/recovery/disk-test", post(recovery_disk_test))
        .route("/api/v1/recovery/diagnostics", get(recovery_diagnostics))
        .route("/api/v1/recovery/network", get(recovery_network))
        .route("/api/v1/recovery/network-test", post(recovery_network_test))
        .route("/api/v1/recovery/logs", get(recovery_logs))
        .route("/api/v1/recovery/crashes", get(recovery_crashes))
        .route("/api/v1/recovery/boot", get(recovery_boot))
        .route("/api/v1/recovery/system", get(recovery_system))
        .route("/api/v1/recovery/quarantine", post(recovery_quarantine))
        .route(
            "/api/v1/recovery/settings",
            get(recovery_settings_get).put(recovery_settings_put),
        )
        .route(
            "/api/v1/recovery/host",
            get(recovery_host_status).post(recovery_host_action),
        )
        .route("/api/v1/recovery/restart", post(recovery_restart))
        .route("/api/v1/recovery/self-heal", post(recovery_self_heal))
        .route(
            "/api/v1/shell/report",
            post(shell_report)
                .layer::<_, std::convert::Infallible>(axum::extract::DefaultBodyLimit::max(4096))
                .layer(axum::Extension(Arc::new(
                    crate::repair_limiter::RepairLimiter::default(),
                ))),
        )
        .merge(oidc::routes())
        .merge(crate::preferences::routes())
        .merge(crate::profile::routes())
        .merge(crate::os_mode::routes())
        .merge(crate::terminal::routes())
        .merge(crate::theme_policy::routes())
        .merge(crate::store::routes())
        .merge(crate::host_files::routes())
        .merge(crate::weather_warnings::routes())
        .merge(crate::workspace::routes())
        .merge(crate::files::routes())
        .merge(crate::app_grants::routes())
        .merge(crate::platform_config::routes())
        .merge(crate::system_info::routes())
        .merge(crate::network_settings::routes())
        .merge(crate::app_runtime::routes())
        .merge(crate::browser_auth::routes())
        .merge(crate::setup::routes())
        .merge(crate::admin::routes())
        .merge(crate::offline::routes())
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            audit_activity,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::browser_auth::track_session_client,
        ))
        .with_state(state)
}

/// Expose the router only on a private local socket. A separate HTTPS edge must
/// preserve Host, Origin and Cookie; it must not add trusted identity headers.
pub async fn serve(socket: &Path, state: GatewayState) -> Result<(), GatewayError> {
    serve_router(socket, router(state), false).await
}

/// Group access is explicit and must match the private parent directory group.
/// The default `serve` entry point retains owner-only access.
pub async fn serve_router(
    socket: &Path,
    app: Router,
    group_access: bool,
) -> Result<(), GatewayError> {
    if !socket.is_absolute() {
        return Err(GatewayError::InvalidSocketPath);
    }
    let parent = socket.parent().ok_or(GatewayError::InvalidSocketPath)?;
    let metadata = std::fs::symlink_metadata(parent).map_err(GatewayError::Io)?;
    if !metadata.file_type().is_dir()
        || metadata.file_type().is_symlink()
        || metadata.permissions().mode() & 0o027 != 0
    {
        return Err(GatewayError::InvalidSocketPath);
    }
    let listener = UnixListener::bind(socket).map_err(GatewayError::Io)?;
    if group_access
        && (metadata.permissions().mode() & 0o010 == 0
            || std::fs::symlink_metadata(socket)
                .map_err(GatewayError::Io)?
                .gid()
                != metadata.gid())
    {
        return Err(GatewayError::InvalidSocketPath);
    }
    std::fs::set_permissions(
        socket,
        std::fs::Permissions::from_mode(if group_access { 0o660 } else { 0o600 }),
    )
    .map_err(GatewayError::Io)?;
    axum::serve(listener, app).await.map_err(GatewayError::Io)
}

fn recovery_status_signature(apps: &Arc<crate::AppAccess>) -> Vec<(String, String, String)> {
    let Ok(catalog) = apps.scoped_catalog(crate::AppAccessScope::Recovery) else {
        return Vec::new();
    };
    let mut rows = Vec::with_capacity(catalog.len());
    for app in catalog.into_iter().take(256) {
        let installation = app.installation_id.to_string();
        let state = if app.runtime == "web" {
            if app.launchable {
                "ready".to_owned()
            } else {
                "stopped".to_owned()
            }
        } else {
            match apps.scoped_runtime(
                crate::AppAccessScope::Recovery,
                &app.id,
                &installation,
                crate::RuntimeAction::Status,
            ) {
                Ok(value) => value.as_str().to_owned(),
                Err(_) => "unknown".to_owned(),
            }
        };
        rows.push((app.id, installation, state));
    }
    rows
}

/// Watches real OS runtime state for every installed app and publishes a
/// lightweight signal only when a state changes. Clients fetch the current
/// list on connect and after each signal instead of guessing from local UI.
fn start_app_status_monitor(state: Arc<GatewayState>) {
    let Some(apps) = state.apps.clone() else {
        return;
    };
    let events = state.events.clone();
    let state_dir = state.state_dir.clone();
    tokio::spawn(async move {
        let mut previous: Option<Vec<(String, String, String)>> = None;
        let mut interval = tokio::time::interval(Duration::from_secs(5));
        loop {
            interval.tick().await;
            let apps_for_check = apps.clone();
            let state_dir_for_check = state_dir.clone();
            let Ok((rows, grown)) = tokio::task::spawn_blocking(move || {
                let rows = recovery_status_signature(&apps_for_check);
                let grown = state_dir_for_check
                    .as_deref()
                    .map(|dir| apps_for_check.auto_grow_app_memory_limits(dir))
                    .unwrap_or_default();
                (rows, grown)
            })
            .await
            else {
                continue;
            };
            if rows.is_empty() {
                continue;
            }
            let changed = previous.as_ref().is_some_and(|last| last != &rows) || !grown.is_empty();
            if changed {
                events.publish_all(rumahl_ui_contracts::ShellEvent::app_status_changed());
            }
            previous = Some(rows);
        }
    });
}

async fn app_statuses(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let identity = match credential(&headers) {
        Ok(token) => match authenticate(&state, &token).await {
            Ok(identity) => identity,
            Err(error) => return backend_error(error),
        },
        Err(_) => return error(StatusCode::UNAUTHORIZED),
    };
    let include_usage = query.get("usage").is_some_and(|value| value == "true");
    if query.len() > usize::from(include_usage) {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let result = tokio::task::spawn_blocking(move || {
        let catalog = apps.catalog(identity)?;
        let mut rows = Vec::with_capacity(catalog.len());
        for app in catalog.into_iter().take(256) {
            let installation = app.installation_id.to_string();
            if app.runtime == "web" {
                rows.push(serde_json::json!({
                    "id": app.id,
                    "installationId": installation,
                    "runtime": app.runtime,
                    "state": if app.launchable { "ready" } else { "stopped" },
                }));
                continue;
            }
            match apps.runtime_monitor(identity, &app.id, &installation, include_usage) {
                Ok((runtime, usage)) => rows.push(serde_json::json!({
                    "id": app.id,
                    "installationId": installation,
                    "runtime": app.runtime,
                    "state": runtime.as_str(),
                    "usage": usage.map(|usage| serde_json::json!({
                        "cpuPercent": usage.cpu_percent,
                        "memoryBytes": usage.memory_bytes,
                    })),
                })),
                Err(_) => rows.push(serde_json::json!({
                    "id": app.id,
                    "installationId": installation,
                    "runtime": app.runtime,
                    "state": "unknown",
                })),
            }
        }
        Ok::<_, crate::AppAccessError>(rows)
    })
    .await;
    match result {
        Ok(Ok(apps)) => {
            let mut response = axum::Json(serde_json::json!({
                "statusVersion": 1,
                "apps": apps,
            }))
            .into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn app_catalog(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let identity = match credential(&headers) {
        Ok(token) => match authenticate(&state, &token).await {
            Ok(identity) => identity,
            Err(error) => return backend_error(error),
        },
        Err(_) => return error(StatusCode::UNAUTHORIZED),
    };
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    match tokio::task::spawn_blocking(move || apps.catalog(identity)).await {
        Ok(Ok(apps)) => {
            let apps: Vec<_> = apps.into_iter().map(|app| serde_json::json!({
                "id": app.id, "installationId": app.installation_id.to_string(), "title": app.title,
                "version": app.version, "launchable": app.launchable, "background": app.background, "capabilities": app.capabilities,
                "systemCapabilities": app.system_capabilities,
                "runtime": app.runtime, "lifecycle": app.lifecycle, "connectors": app.connectors,
                "system": app.system,
            })).collect();
            let mut response =
                axum::Json(serde_json::json!({"catalogVersion": 1, "apps": apps})).into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}
async fn app_launch(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    if body.len() > 1024 {
        return error(StatusCode::PAYLOAD_TOO_LARGE);
    }
    if headers.get("content-type").and_then(|v| v.to_str().ok()) != Some("application/json") {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let identity = match credential(&headers) {
        Ok(token) => match authenticate(&state, &token).await {
            Ok(identity) => identity,
            Err(error) => return backend_error(error),
        },
        Err(_) => return error(StatusCode::UNAUTHORIZED),
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(object) = value.as_object() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if object
        .keys()
        .any(|key| key != "installationId" && key != "lease" && key != "subapp")
    {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(installation) = value
        .get("installationId")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
    else {
        return error(StatusCode::BAD_REQUEST);
    };
    // A web app renews with its 64-character lease; a streamed app renews
    // with the session id the previous launch returned, so the supervisor can
    // reuse the running session instead of starting a second one.
    let lease = match value.get("lease") {
        None => None,
        Some(serde_json::Value::String(s))
            if s.len() == 64
                || uuid::Uuid::try_parse(s).is_ok_and(|parsed| parsed.to_string() == *s) =>
        {
            Some(s.clone())
        }
        _ => return error(StatusCode::BAD_REQUEST),
    };
    let subapp = match value.get("subapp") {
        None => None,
        Some(serde_json::Value::String(id))
            if lease.is_none() && crate::stream_files::subapp_id_ok(id) =>
        {
            Some(id.clone())
        }
        _ => return error(StatusCode::BAD_REQUEST),
    };
    if crate::recovery_settings::load(state.state_dir.as_deref()).safe_mode {
        let mut response =
            axum::Json(serde_json::json!({"launchError": "safe-mode"})).into_response();
        *response.status_mut() = StatusCode::LOCKED;
        secure_headers(&mut response);
        return response;
    }
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let shell_host = headers
        .get("host")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let scheme = request_scheme(&headers);
    match tokio::task::spawn_blocking(move || {
        apps.launch_with_folders_for_scheme(
            identity,
            &id,
            &installation,
            lease.as_deref(),
            None,
            subapp.as_deref(),
            &shell_host,
            scheme,
        )
    })
    .await
    {
        Ok(Ok(launch)) => {
            let body = match launch.presentation {
                crate::LaunchPresentation::Web { lease, frame_url } => serde_json::json!({
                    "launchVersion": 1,
                    "presentation": "web",
                    "id": launch.app.id,
                    "installationId": launch.app.installation_id.to_string(),
                    "lease": lease,
                    "frameUrl": frame_url,
                    "renewAfterSeconds": 30,
                }),
                crate::LaunchPresentation::Stream {
                    session_id,
                    title,
                    guest_chrome,
                    window_bridge,
                    subapp_started,
                } => serde_json::json!({
                    "launchVersion": 1,
                    "presentation": "stream",
                    "id": launch.app.id,
                    "installationId": launch.app.installation_id.to_string(),
                    "sessionId": session_id,
                    "title": title,
                    "guestChrome": guest_chrome,
                    "windowBridge": window_bridge,
                    "subappStarted": subapp_started,
                    "renewAfterSeconds": 30,
                }),
            };
            let mut response = axum::Json(body).into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn surface_frame(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    if headers.get("content-type").and_then(|v| v.to_str().ok()) != Some("application/json") {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let recovery = crate::recovery_settings::load(state.state_dir.as_deref());
    if recovery.safe_mode {
        let mut response =
            axum::Json(serde_json::json!({"surfaceError": "safe-mode"})).into_response();
        *response.status_mut() = StatusCode::LOCKED;
        secure_headers(&mut response);
        return response;
    }
    let identity = match credential(&headers) {
        Ok(token) => match authenticate(&state, &token).await {
            Ok(identity) => identity,
            Err(error) => return backend_error(error),
        },
        Err(_) => return error(StatusCode::UNAUTHORIZED),
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(object) = value.as_object() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if object
        .keys()
        .any(|key| key != "installationId" && key != "lease")
    {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(app) = value
        .get("installationId")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
    else {
        return error(StatusCode::BAD_REQUEST);
    };
    let lease = match value.get("lease") {
        None => None,
        Some(serde_json::Value::String(s))
            if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            Some(s.clone())
        }
        _ => return error(StatusCode::BAD_REQUEST),
    };
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let scheme = request_scheme(&headers);
    match tokio::task::spawn_blocking(move || {
        apps.surface_for_scheme(identity, &app, &id, lease.as_deref(), scheme)
    })
    .await
    {
        Ok(Ok(launch)) => {
            if crate::recovery_settings::is_disabled(&recovery, &launch.app.id) {
                return error(StatusCode::NOT_FOUND);
            }
            let mut response = axum::Json(serde_json::json!({
                "frameVersion": 1,
                "surfaceId": launch.surface,
                "appId": launch.app.id,
                "installationId": launch.app.installation_id.to_string(),
                "lease": launch.lease,
                "frameUrl": launch.frame_url,
                "renewAfterSeconds": 30,
            }))
            .into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn app_settings(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let identity = match credential(&headers) {
        Ok(token) => match authenticate(&state, &token).await {
            Ok(identity) => identity,
            Err(error) => return backend_error(error),
        },
        Err(_) => return error(StatusCode::UNAUTHORIZED),
    };
    if query.len() != 1 {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(installation) = query.get("installationId") else {
        return error(StatusCode::BAD_REQUEST);
    };
    let installation = installation.clone();
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    match tokio::task::spawn_blocking(move || apps.settings(identity, &id, &installation)).await {
        Ok(Ok(settings)) => settings_response(settings),
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

fn settings_response(settings: crate::AppSettingsInfo) -> Response {
    let manifest: Vec<_> = settings
        .manifest
        .into_iter()
        .map(|setting| {
            let options: Vec<_> = setting
                .options
                .into_iter()
                .map(|option| serde_json::json!({"value": option.value, "label": option.label}))
                .collect();
            serde_json::json!({
                "key": setting.key,
                "title": setting.title,
                "description": setting.description,
                "type": setting.kind,
                "required": setting.required,
                "options": options,
                "environment": setting.environment,
                "default": setting.default,
            })
        })
        .collect();
    let mut response = axum::Json(serde_json::json!({
        "settingsVersion": 1,
        "id": settings.app.id,
        "installationId": settings.app.installation_id.to_string(),
        "manifest": manifest,
        "values": settings.values,
        "secrets": settings.secrets,
        "extended": serde_json::Value::Null,
    }))
    .into_response();
    secure_headers(&mut response);
    response
}

/// Writes manifest-declared setting values. Secrets are accepted write-only
/// and are never echoed back; the response contains only `configured` flags.
async fn update_app_settings(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let identity = match credential(&headers) {
        Ok(token) => match authenticate(&state, &token).await {
            Ok(identity) => identity,
            Err(error) => return backend_error(error),
        },
        Err(_) => return error(StatusCode::UNAUTHORIZED),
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
    if object.keys().any(|key| key != "values") {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(values) = object.get("values").and_then(|value| value.as_object()) else {
        return error(StatusCode::BAD_REQUEST);
    };
    if values.len() > MAX_APP_SETTINGS {
        return error(StatusCode::BAD_REQUEST);
    }
    let values: std::collections::HashMap<String, serde_json::Value> = values
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let id_for_call = id.clone();
    let installation_for_call = installation.clone();
    let apps_for_write = apps.clone();
    match tokio::task::spawn_blocking(move || {
        apps_for_write.update_settings(identity, &id_for_call, &installation_for_call, values)
    })
    .await
    {
        Ok(Ok(())) => {
            match tokio::task::spawn_blocking(move || apps.settings(identity, &id, &installation))
                .await
            {
                Ok(Ok(settings)) => settings_response(settings),
                Ok(Err(error)) => crate::app_error(error),
                Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
            }
        }
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

/// Read-only access to an app's private data directory. Only the app owner may
/// read it, and only in advanced mode or above.
async fn app_data(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let identity = match credential(&headers) {
        Ok(token) => match authenticate(&state, &token).await {
            Ok(identity) => identity,
            Err(error) => return backend_error(error),
        },
        Err(_) => return error(StatusCode::UNAUTHORIZED),
    };
    if query.len() < 2 || query.len() > 3 {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(installation) = query.get("installationId").cloned() else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(device) = query
        .get("device")
        .and_then(|value| BrowserProfileId::parse(value))
    else {
        return error(StatusCode::BAD_REQUEST);
    };
    let path = query.get("path").cloned().unwrap_or_default();

    let Some(mode_repository) = state.os_mode.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let user = identity.user_id;
    let mode = match tokio::task::spawn_blocking(move || mode_repository.load(user, device)).await {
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
    let requested = path.clone();
    match tokio::task::spawn_blocking(move || apps.data(identity, &id, &installation, &requested))
        .await
    {
        Ok(Ok(data)) => {
            let value = match data {
                crate::AppData::Directory(entries) => serde_json::json!({
                    "dataVersion": 1,
                    "kind": "directory",
                    "path": path,
                    "entries": entries.into_iter().map(|entry| serde_json::json!({
                        "name": entry.name, "directory": entry.directory, "size": entry.size,
                    })).collect::<Vec<_>>(),
                }),
                crate::AppData::File {
                    bytes,
                    content_type,
                } => {
                    let text = if bytes.len() <= 256 * 1024 {
                        std::str::from_utf8(&bytes).ok().map(str::to_owned)
                    } else {
                        None
                    };
                    serde_json::json!({
                        "dataVersion": 1,
                        "kind": "file",
                        "path": path,
                        "size": bytes.len(),
                        "contentType": content_type,
                        "text": text,
                    })
                }
            };
            let mut response = axum::Json(value).into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn app_dependents(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let identity = match credential(&headers) {
        Ok(token) => match authenticate(&state, &token).await {
            Ok(identity) => identity,
            Err(cause) => return backend_error(cause),
        },
        Err(_) => return error(StatusCode::UNAUTHORIZED),
    };
    let Some(installation) = query.get("installationId").cloned() else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    match tokio::task::spawn_blocking(move || apps.dependents(identity, &id, &installation)).await {
        Ok(Ok(dependents)) => {
            let mut response =
                axum::Json(serde_json::json!({"dependents": dependents})).into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(cause)) => crate::app_error(cause),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

/// Whether the user holds an administrator role. Policies that reserve an
/// action for administrators check this beside the policy.
pub(super) async fn administrator(state: &Arc<GatewayState>, user: rumahl_core::UserId) -> bool {
    let Some(admin) = state.admin.clone() else {
        return false;
    };
    match tokio::task::spawn_blocking(move || admin.role(user)).await {
        Ok(Ok(role)) => role.is_administrator(),
        _ => false,
    }
}

async fn app_uninstall(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    if headers.get("content-type").and_then(|v| v.to_str().ok()) != Some("application/json") {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let identity = match credential(&headers) {
        Ok(token) => match authenticate(&state, &token).await {
            Ok(identity) => identity,
            Err(error) => return backend_error(error),
        },
        Err(_) => return error(StatusCode::UNAUTHORIZED),
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(object) = value.as_object() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if object
        .keys()
        .any(|key| key != "installationId" && key != "cascade")
    {
        return error(StatusCode::BAD_REQUEST);
    }
    let cascade = match value.get("cascade") {
        None => false,
        Some(serde_json::Value::Bool(value)) => *value,
        Some(_) => return error(StatusCode::BAD_REQUEST),
    };
    let Some(installation) = value
        .get("installationId")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
    else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    // A policy can reserve uninstalls for administrators.
    if !state
        .policies
        .clone()
        .is_none_or(|policies| policies.app_uninstall_allowed(identity.user_id))
        && !administrator(&state, identity.user_id).await
    {
        return error(StatusCode::FORBIDDEN);
    }
    let user = identity.user_id;
    let title = apps.catalog(identity).ok().and_then(|catalog| {
        catalog
            .into_iter()
            .find(|app| app.id == id && app.installation_id.to_string() == installation)
            .map(|app| app.title)
    });
    let state_for_task = state.clone();
    let audit_id = id.clone();
    let operation = state.app_operations.start(
        user,
        Some(id.clone()),
        title,
        crate::AppOperationKind::Uninstall,
        move |reporter| {
            reporter.stage(crate::AppOperationStage::Removing);
            let result = if cascade {
                apps.uninstall_cascade(identity, &id, &installation)
            } else {
                apps.uninstall(identity, &id, &installation)
            };
            match result {
                Ok(()) => {
                    record_audit(
                        &state_for_task,
                        rumahl_core::AuditActor::User(user),
                        rumahl_core::AuditAction::AppUninstalled,
                        rumahl_core::AuditOutcome::Success,
                        Some(audit_id.as_str()),
                    );
                    if let Some(warnings) = state_for_task.weather_warnings.clone() {
                        let source = audit_id.clone();
                        let now = i64::try_from(now_seconds())
                            .unwrap_or(i64::MAX / 1_000)
                            .saturating_mul(1_000);
                        let _ = warnings.forget_source(&source, now);
                        state_for_task
                            .events
                            .publish_all(rumahl_ui_contracts::ShellEvent::warnings_changed());
                    }
                    Ok(None)
                }
                Err(error) => {
                    let target = app_failure_target(&audit_id, &error);
                    record_audit(
                        &state_for_task,
                        rumahl_core::AuditActor::User(user),
                        rumahl_core::AuditAction::AppUninstalled,
                        rumahl_core::AuditOutcome::Failure,
                        Some(target.as_str()),
                    );
                    Err(error)
                }
            }
        },
    );
    match operation {
        Ok(snapshot) => {
            record_audit(
                &state,
                rumahl_core::AuditActor::User(user),
                rumahl_core::AuditAction::AppOperationStarted,
                rumahl_core::AuditOutcome::Success,
                snapshot.app_id.as_deref().or(Some("app")),
            );
            let mut response = axum::Json(snapshot.to_json()).into_response();
            *response.status_mut() = StatusCode::ACCEPTED;
            secure_headers(&mut response);
            response
        }
        Err(error) => crate::app_error(error),
    }
}

async fn app_runtime_status(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let identity = match credential(&headers) {
        Ok(token) => match authenticate(&state, &token).await {
            Ok(identity) => identity,
            Err(error) => return backend_error(error),
        },
        Err(_) => return error(StatusCode::UNAUTHORIZED),
    };
    let include_usage = query.get("usage").is_some_and(|value| value == "true");
    if query.len() != if include_usage { 2 } else { 1 } {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(installation) = query.get("installationId").cloned() else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let app_id = id.clone();
    let installation_id = installation.clone();
    match tokio::task::spawn_blocking(move || {
        apps.runtime_monitor(identity, &app_id, &installation_id, include_usage)
    })
    .await
    {
        Ok(Ok((runtime, usage))) => {
            let mut response = axum::Json(serde_json::json!({
                "runtimeVersion": 1,
                "id": id,
                "installationId": installation,
                "state": runtime.as_str(),
                "usage": usage.map(|usage| serde_json::json!({
                    "cpuPercent": usage.cpu_percent,
                    "memoryBytes": usage.memory_bytes,
                })),
            }))
            .into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn app_runtime_action(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    if body.len() > 1024 {
        return error(StatusCode::PAYLOAD_TOO_LARGE);
    }
    if headers.get("content-type").and_then(|v| v.to_str().ok()) != Some("application/json") {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let identity = match credential(&headers) {
        Ok(token) => match authenticate(&state, &token).await {
            Ok(identity) => identity,
            Err(error) => return backend_error(error),
        },
        Err(_) => return error(StatusCode::UNAUTHORIZED),
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(object) = value.as_object() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if object
        .keys()
        .any(|key| key != "installationId" && key != "action")
    {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(installation) = value
        .get("installationId")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
    else {
        return error(StatusCode::BAD_REQUEST);
    };
    let action = match value.get("action").and_then(|v| v.as_str()) {
        Some("start") => crate::RuntimeAction::Start,
        Some("stop") => crate::RuntimeAction::Stop,
        _ => return error(StatusCode::BAD_REQUEST),
    };
    let user = identity.user_id;
    let starting = matches!(action, crate::RuntimeAction::Start);
    if starting && crate::recovery_settings::load(state.state_dir.as_deref()).safe_mode {
        return error(StatusCode::FORBIDDEN);
    }
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let title = apps.catalog(identity).ok().and_then(|catalog| {
        catalog
            .into_iter()
            .find(|app| app.id == id && app.installation_id.to_string() == installation)
            .map(|app| app.title)
    });
    let state_for_task = state.clone();
    let app_id = id.clone();
    let installation_id = installation.clone();
    let audit_id = id.clone();
    let operation = state.app_operations.start(
        user,
        Some(id.clone()),
        title,
        if starting {
            crate::AppOperationKind::Start
        } else {
            crate::AppOperationKind::Stop
        },
        move |reporter| {
            if starting {
                reporter.update(
                    crate::AppProgressUpdate::new(crate::AppOperationStage::Starting, 5)
                        .with_detail("Starting app"),
                );
            } else {
                reporter.update(
                    crate::AppProgressUpdate::new(crate::AppOperationStage::Stopping, 10)
                        .with_detail("Stopping app"),
                );
            }
            let progress: crate::AppProgressReporter = {
                let reporter = reporter.clone();
                Arc::new(move |update| reporter.update(update))
            };
            let result = if starting {
                apps.runtime_with_progress(identity, &app_id, &installation_id, action, progress)
            } else {
                apps.runtime(identity, &app_id, &installation_id, action)
            };
            match result {
                Ok(runtime) => {
                    record_audit(
                        &state_for_task,
                        rumahl_core::AuditActor::User(user),
                        if starting {
                            rumahl_core::AuditAction::AppRuntimeStarted
                        } else {
                            rumahl_core::AuditAction::AppRuntimeStopped
                        },
                        rumahl_core::AuditOutcome::Success,
                        Some(audit_id.as_str()),
                    );
                    Ok(Some(serde_json::json!({
                        "runtimeVersion": 1,
                        "id": app_id,
                        "installationId": installation_id,
                        "state": runtime.as_str(),
                    })))
                }
                Err(error) => {
                    let target = app_failure_target(&audit_id, &error);
                    record_audit(
                        &state_for_task,
                        rumahl_core::AuditActor::User(user),
                        if starting {
                            rumahl_core::AuditAction::AppRuntimeStarted
                        } else {
                            rumahl_core::AuditAction::AppRuntimeStopped
                        },
                        rumahl_core::AuditOutcome::Failure,
                        Some(target.as_str()),
                    );
                    Err(error)
                }
            }
        },
    );
    match operation {
        Ok(snapshot) => {
            record_audit(
                &state,
                rumahl_core::AuditActor::User(user),
                rumahl_core::AuditAction::AppOperationStarted,
                rumahl_core::AuditOutcome::Success,
                snapshot.app_id.as_deref().or(Some("app")),
            );
            state
                .events
                .publish_all(rumahl_ui_contracts::ShellEvent::state_changed());
            let mut response = axum::Json(snapshot.to_json()).into_response();
            *response.status_mut() = StatusCode::ACCEPTED;
            secure_headers(&mut response);
            response
        }
        Err(error) => crate::app_error(error),
    }
}

async fn capabilities_invoke(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    if body.len() > 4096 {
        return error(StatusCode::PAYLOAD_TOO_LARGE);
    }
    if headers.get("content-type").and_then(|v| v.to_str().ok()) != Some("application/json") {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let identity = match credential(&headers) {
        Ok(token) => match authenticate(&state, &token).await {
            Ok(identity) => identity,
            Err(error) => return backend_error(error),
        },
        Err(_) => return error(StatusCode::UNAUTHORIZED),
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(object) = value.as_object() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if object
        .keys()
        .any(|key| key != "capability" && key != "resource")
    {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(capability) = value
        .get("capability")
        .and_then(|v| v.as_str())
        .filter(|value| value.len() <= 200)
        .map(str::to_owned)
    else {
        return error(StatusCode::BAD_REQUEST);
    };
    let resource = match value.get("resource") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::Object(resource)) => {
            if resource
                .keys()
                .any(|key| key != "namespace" && key != "kind" && key != "key")
            {
                return error(StatusCode::BAD_REQUEST);
            }
            let (Some(namespace), Some(kind), Some(key)) = (
                resource.get("namespace").and_then(|v| v.as_str()),
                resource.get("kind").and_then(|v| v.as_str()),
                resource.get("key").and_then(|v| v.as_str()),
            ) else {
                return error(StatusCode::BAD_REQUEST);
            };
            Some(crate::CapabilityResource {
                namespace: namespace.to_owned(),
                kind: kind.to_owned(),
                key: key.to_owned(),
            })
        }
        _ => return error(StatusCode::BAD_REQUEST),
    };
    let user = identity.user_id;
    let audit_capability = capability.clone();
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    match tokio::task::spawn_blocking(move || {
        apps.invoke_capability(identity, capability, resource)
    })
    .await
    {
        Ok(Ok(result)) => {
            let denied = result.outcome.as_str() == "denied";
            record_audit(
                &state,
                rumahl_core::AuditActor::User(user),
                if denied {
                    rumahl_core::AuditAction::CapabilityDenied
                } else {
                    rumahl_core::AuditAction::CapabilityInvoked
                },
                if denied {
                    rumahl_core::AuditOutcome::Denied
                } else {
                    rumahl_core::AuditOutcome::Success
                },
                Some(audit_capability.as_str()),
            );
            let value = result
                .result
                .as_deref()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok());
            let browser = result.browser.as_ref().map(|delivery| {
                serde_json::json!({
                    "appId": delivery.app_id,
                    "installationId": delivery.installation_id,
                })
            });
            let mut response = axum::Json(serde_json::json!({
                "capabilityVersion": 1,
                "outcome": result.outcome.as_str(),
                "result": value,
                "browser": browser,
            }))
            .into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(error)) => {
            record_audit(
                &state,
                rumahl_core::AuditActor::User(user),
                rumahl_core::AuditAction::CapabilityInvoked,
                rumahl_core::AuditOutcome::Failure,
                Some(audit_capability.as_str()),
            );
            crate::app_error(error)
        }
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

/// Fast structural check of a base64 upload field: padded standard alphabet
/// with no embedded whitespace or invalid characters. Decoding happens later
/// on the operation thread.
fn valid_base64_content(value: &str) -> bool {
    let bytes = value.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return false;
    }
    let padding = bytes.iter().rev().take_while(|byte| **byte == b'=').count();
    if padding > 2 {
        return false;
    }
    bytes[..bytes.len() - padding]
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/'))
}

async fn app_import(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    if headers.get("content-type").and_then(|v| v.to_str().ok()) != Some("application/json") {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let identity = match credential(&headers) {
        Ok(token) => match authenticate(&state, &token).await {
            Ok(identity) => identity,
            Err(error) => return backend_error(error),
        },
        Err(_) => return error(StatusCode::UNAUTHORIZED),
    };
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct ImportRequest {
        import_version: serde_json::Value,
        files: Vec<ImportFile>,
        device: serde_json::Value,
        #[serde(default)]
        operation: Option<Option<serde_json::Value>>,
        #[serde(default)]
        install_origin: Option<Option<serde_json::Value>>,
        #[serde(default)]
        allow_unsigned: Option<Option<serde_json::Value>>,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ImportFile {
        path: String,
        content: String,
    }
    let request =
        match tokio::task::spawn_blocking(move || serde_json::from_slice::<ImportRequest>(&body))
            .await
        {
            Ok(Ok(request)) => request,
            _ => return error(StatusCode::BAD_REQUEST),
        };
    let operation = match request.operation {
        None => crate::AppOperationKind::Install,
        Some(Some(value)) if value.as_str() == Some("install") => crate::AppOperationKind::Install,
        Some(Some(value)) if value.as_str() == Some("update") => crate::AppOperationKind::Update,
        Some(_) => return error(StatusCode::BAD_REQUEST),
    };
    let (store_install, system_install, custom_install) = match request.install_origin {
        None => (false, false, false),
        Some(Some(origin)) if origin.as_str() == Some("store") => (true, false, false),
        Some(Some(origin)) if origin.as_str() == Some("system-store") => (true, true, false),
        // A ZIP uploaded in Store -> Installed Apps. It is not from a marketplace
        // and requires an explicit warning/consent flag.
        Some(Some(origin)) if origin.as_str() == Some("custom") => (false, false, true),
        Some(_) => return error(StatusCode::BAD_REQUEST),
    };
    let allow_unsigned = match request.allow_unsigned {
        None => false,
        Some(Some(flag)) => match flag.as_bool() {
            Some(flag) => flag,
            None => return error(StatusCode::BAD_REQUEST),
        },
        Some(None) => return error(StatusCode::BAD_REQUEST),
    };
    if (custom_install && !allow_unsigned) || (!custom_install && allow_unsigned) {
        return error(StatusCode::BAD_REQUEST);
    }
    if request.import_version.as_i64() != Some(1) {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(device) = request.device.as_str().and_then(BrowserProfileId::parse) else {
        return error(StatusCode::BAD_REQUEST);
    };
    // Manual package-folder imports require Advanced. Store installs are the
    // guided-mode exception: they are explicit, first-party UI actions and the
    // package still passes signature and payload verification.
    let Some(mode_repository) = state.os_mode.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let user = identity.user_id;
    let mode = match tokio::task::spawn_blocking(move || mode_repository.load(user, device)).await {
        Ok(Ok(settings)) => settings.effective_mode(),
        Ok(Err(_)) | Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
    };
    if !(mode.policy().can_install_apps()
        || (store_install || custom_install) && mode.policy().is_guided())
    {
        return error(StatusCode::FORBIDDEN);
    }
    // A policy can reserve installs for administrators.
    if !state
        .policies
        .clone()
        .is_none_or(|policies| policies.store_install_allowed(identity.user_id))
        && !administrator(&state, identity.user_id).await
    {
        return error(StatusCode::FORBIDDEN);
    }
    if request.files.is_empty() || request.files.len() > 2048 {
        return error(StatusCode::BAD_REQUEST);
    }
    let mut upload = Vec::with_capacity(request.files.len());
    for file in request.files {
        if file.path.is_empty()
            || file.path.len() > 1024
            || file
                .path
                .split('/')
                .any(|segment| segment.is_empty() || segment == "." || segment == "..")
        {
            return error(StatusCode::BAD_REQUEST);
        }
        if !valid_base64_content(&file.content) {
            return error(StatusCode::BAD_REQUEST);
        }
        upload.push(crate::PackageEncodedFile {
            path: file.path,
            content: file.content,
        });
    }
    // Only package.json is decoded here to derive the operation hints and the
    // privileged-install check. The remaining payload is decoded and written
    // on the background operation thread so the HTTP call returns promptly.
    let package_manifest = upload
        .iter()
        .find(|file| file.path == "package.json")
        .and_then(|file| {
            base64::engine::general_purpose::STANDARD
                .decode(file.content.as_bytes())
                .ok()
        })
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    let system_declared = package_manifest.as_ref().and_then(|value| {
        value
            .get("app")
            .and_then(|app| app.get("system"))
            .and_then(|system| system.as_str())
            .map(str::to_owned)
    });
    // Official Store service providers carry a signed `app.service` block but
    // no privileged `app.system` kind. They install through the normal trust
    // store as always-on app services, not as OS system packages.
    let service_provider = package_manifest
        .as_ref()
        .and_then(|value| value.get("app"))
        .and_then(|app| app.get("service"))
        .is_some_and(serde_json::Value::is_object);
    if custom_install && system_declared.is_some() {
        // Custom ZIPs are ordinary user apps; privileged system packages stay
        // on the signed system-store path.
        return error(StatusCode::FORBIDDEN);
    }
    match (system_declared.as_deref(), system_install) {
        (Some("app" | "service"), true) => {
            let Some(admin) = state.admin.clone() else {
                return error(StatusCode::FORBIDDEN);
            };
            let user = identity.user_id;
            let role = match tokio::task::spawn_blocking(move || admin.role(user)).await {
                Ok(Ok(role)) => role,
                _ => return error(StatusCode::FORBIDDEN),
            };
            if !role.is_administrator() {
                return error(StatusCode::FORBIDDEN);
            }
        }
        (Some(_), false) => return error(StatusCode::FORBIDDEN),
        (Some(_), true) => return error(StatusCode::BAD_REQUEST),
        (None, true) if service_provider => {}
        (None, true) => return error(StatusCode::BAD_REQUEST),
        (None, false) => {}
    }
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let app_id_hint = package_manifest
        .as_ref()
        .and_then(|value| value.get("app"))
        .and_then(|app| app.get("appId"))
        .and_then(|value| value.as_str())
        .filter(|value| {
            !value.is_empty()
                && value.len() <= 255
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        })
        .map(str::to_owned);
    let title_hint = package_manifest
        .as_ref()
        .and_then(|value| value.get("app"))
        .and_then(|app| app.get("displayName"))
        .and_then(|value| value.as_str())
        .map(|value| value.chars().take(160).collect::<String>());
    let user = identity.user_id;
    let audit_target = app_id_hint.clone();
    let state_for_task = state.clone();
    let operation =
        state
            .app_operations
            .start(user, app_id_hint, title_hint, operation, move |reporter| {
                let progress: crate::AppProgressReporter =
                    Arc::new(move |update| reporter.update(update));
                match apps.import_package_encoded_with_progress(
                    identity,
                    upload,
                    allow_unsigned,
                    Some(progress),
                ) {
                    Ok(app) => {
                        record_audit(
                            &state_for_task,
                            rumahl_core::AuditActor::User(user),
                            rumahl_core::AuditAction::AppInstalled,
                            rumahl_core::AuditOutcome::Success,
                            Some(app.id.as_str()),
                        );
                        Ok(Some(crate::imported_result(&app)))
                    }
                    Err(error) => {
                        let target =
                            app_failure_target(audit_target.as_deref().unwrap_or("app"), &error);
                        record_audit(
                            &state_for_task,
                            rumahl_core::AuditActor::User(user),
                            rumahl_core::AuditAction::AppInstalled,
                            rumahl_core::AuditOutcome::Failure,
                            Some(target.as_str()),
                        );
                        Err(error)
                    }
                }
            });
    match operation {
        Ok(snapshot) => {
            record_audit(
                &state,
                rumahl_core::AuditActor::User(user),
                rumahl_core::AuditAction::AppOperationStarted,
                rumahl_core::AuditOutcome::Success,
                snapshot.app_id.as_deref().or(Some("app")),
            );
            let mut response = axum::Json(snapshot.to_json()).into_response();
            *response.status_mut() = StatusCode::ACCEPTED;
            secure_headers(&mut response);
            response
        }
        Err(error) => crate::app_error(error),
    }
}

async fn app_operations_list(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
) -> Response {
    let identity = match credential(&headers) {
        Ok(token) => match authenticate(&state, &token).await {
            Ok(identity) => identity,
            Err(error) => return backend_error(error),
        },
        Err(_) => return error(StatusCode::UNAUTHORIZED),
    };
    let operations: Vec<_> = state
        .app_operations
        .list(identity.user_id)
        .into_iter()
        .map(|operation| operation.to_json())
        .collect();
    let mut response = axum::Json(serde_json::json!({
        "operationListVersion": 1,
        "operations": operations,
    }))
    .into_response();
    secure_headers(&mut response);
    response
}

async fn app_operation_status(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
) -> Response {
    let identity = match credential(&headers) {
        Ok(token) => match authenticate(&state, &token).await {
            Ok(identity) => identity,
            Err(error) => return backend_error(error),
        },
        Err(_) => return error(StatusCode::UNAUTHORIZED),
    };
    if id.is_empty() || id.len() > 64 {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(operation) = state.app_operations.get(identity.user_id, &id) else {
        return crate::app_error(crate::AppAccessError::Action {
            code: "operation-not-found".to_owned(),
            detail: Some(id),
            retryable: false,
        });
    };
    let mut response = axum::Json(operation.to_json()).into_response();
    secure_headers(&mut response);
    response
}

async fn shell_fallback(
    State(state): State<Arc<GatewayState>>,
    OriginalUri(uri): OriginalUri,
    method: axum::http::Method,
    headers: HeaderMap,
) -> Response {
    if method != axum::http::Method::GET && method != axum::http::Method::HEAD {
        return error(StatusCode::METHOD_NOT_ALLOWED);
    }
    if !crate::browser_auth::valid_shell_target(&uri.to_string()) {
        return error(StatusCode::NOT_FOUND);
    }
    shell(State(state), OriginalUri(uri), headers).await
}

async fn shell(
    State(state): State<Arc<GatewayState>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    if !crate::browser_auth::valid_shell_target(&uri.to_string()) {
        return error(StatusCode::BAD_REQUEST);
    }
    if crate::setup::is_required(&state).await {
        return crate::setup::redirect_to_setup();
    }
    let Ok(credential) = credential(&headers) else {
        return if state.browser_sessions.is_some() {
            crate::browser_auth::login_redirect_to(&uri.to_string())
        } else {
            error(StatusCode::UNAUTHORIZED)
        };
    };
    let identity = match authenticate(&state, &credential).await {
        Ok(identity) => identity,
        Err(ShellBackendError::Unauthorized) if state.browser_sessions.is_some() => {
            return crate::browser_auth::login_redirect_to(&uri.to_string());
        }
        Err(error) => return backend_error(error),
    };
    let snapshot = match load_snapshot(&state, &credential, device_cookie(&headers)).await {
        Ok(snapshot) => snapshot,
        Err(error) => return backend_error(error),
    };
    let Ok(snapshot_json) = snapshot.to_json() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let frame_origins = frame_origins(&state, identity, &snapshot);
    let mut nonce_bytes = [0_u8; 24];
    rand::rng().fill_bytes(&mut nonce_bytes);
    let nonce: String = nonce_bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    match ssr::render(
        &state.config.ssr_socket,
        &snapshot_json,
        &nonce,
        &frame_origins,
        &uri.to_string(),
    )
    .await
    {
        Ok(html) => {
            let mut response = Response::new(Body::from(html.body));
            response.headers_mut().insert(
                CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            );
            if let Ok(csp) = HeaderValue::from_str(&html.csp) {
                response.headers_mut().insert(CONTENT_SECURITY_POLICY, csp);
            } else {
                return error(StatusCode::SERVICE_UNAVAILABLE);
            }
            secure_headers(&mut response);
            response
        }
        Err(()) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

/// Configured shell hosts and detected device addresses. This is public like
/// the sign-in page, which already displays the same information.
async fn device_addresses(State(state): State<Arc<GatewayState>>) -> Response {
    let addresses: Vec<String> = state
        .config
        .allowed_origins
        .iter()
        .map(|origin| origin.origin().ascii_serialization())
        .collect();
    axum::Json(serde_json::json!({ "addresses": addresses })).into_response()
}

async fn snapshot(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let Ok(credential) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    if let Err(error) = authenticate(&state, &credential).await {
        return backend_error(error);
    }
    let snapshot = match load_snapshot(&state, &credential, device_cookie(&headers)).await {
        Ok(snapshot) => snapshot,
        Err(error) => return backend_error(error),
    };
    let Ok(json) = snapshot.to_json() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let mut response = Response::new(Body::from(json));
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    secure_headers(&mut response);
    response
}

async fn widget_frame(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
) -> Response {
    let Ok(credential) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let identity = match authenticate(&state, &credential).await {
        Ok(identity) => identity,
        Err(error) => return backend_error(error),
    };
    let snapshot = match load_snapshot(&state, &credential, device_cookie(&headers)).await {
        Ok(snapshot) => snapshot,
        Err(error) => return backend_error(error),
    };
    let Some(entrypoint) = widget_entrypoint(&snapshot, &id) else {
        return error(StatusCode::NOT_FOUND);
    };
    let Some(frame_url) = state.widgets.resolve(identity.user_id, &id, entrypoint) else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    if safe_frame_url(&state.config, &frame_url).is_none() {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    }
    let descriptor =
        serde_json::json!({"frameVersion": 1, "contributionId": id, "frameUrl": frame_url});
    let mut response = Response::new(Body::from(descriptor.to_string()));
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    secure_headers(&mut response);
    response
}

async fn stream_list(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let Ok(credential) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let identity = match authenticate(&state, &credential).await {
        Ok(identity) => identity,
        Err(cause) => return backend_error(cause),
    };
    let Some(streams) = &state.streams else {
        return json_response(serde_json::json!({"sessions": []}));
    };
    let sessions = match streams.provider.list(identity) {
        Ok(sessions) => sessions,
        Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
    };
    json_response(serde_json::json!({
        "sessions": sessions.into_iter().map(|session| {
            serde_json::json!({"id": session.id, "title": session.title})
        }).collect::<Vec<_>>()
    }))
}

async fn stream_grant(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let Ok(credential) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let identity = match authenticate(&state, &credential).await {
        Ok(identity) => identity,
        Err(cause) => return backend_error(cause),
    };
    let Some(streams) = &state.streams else {
        return error(StatusCode::NOT_FOUND);
    };
    let ticket = match streams.issue(identity, &id) {
        Ok(ticket) => ticket,
        Err(StreamProviderError::NotFound) => return error(StatusCode::NOT_FOUND),
        Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
    };
    let mut response = json_response(serde_json::json!({"frameUrl": frame_path(&id)}));
    let cookie = if request_scheme(&headers) == "http" {
        format!(
            "{STREAM_COOKIE_HTTP}={ticket}; Path={}; Max-Age=60; HttpOnly; SameSite=Strict",
            frame_path(&id)
        )
    } else {
        format!(
            "{STREAM_COOKIE}={ticket}; Path={}; Max-Age=60; HttpOnly; Secure; SameSite=Strict",
            frame_path(&id)
        )
    };
    match HeaderValue::from_str(&cookie) {
        Ok(value) => {
            response.headers_mut().insert(SET_COOKIE, value);
            response
        }
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

/// Returns and clears the host-bound intents a streamed guest produced. The
/// browser session must own the stream; the guest itself never calls this.
fn stream_file_error(cause: rumahl_core::FileError) -> Response {
    use rumahl_core::FileError;
    error(match cause {
        FileError::Missing => StatusCode::NOT_FOUND,
        FileError::Invalid => StatusCode::BAD_REQUEST,
        FileError::Conflict => StatusCode::CONFLICT,
        FileError::Limit => StatusCode::PAYLOAD_TOO_LARGE,
        FileError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    })
}

#[derive(serde::Deserialize)]
struct FilePickerQuery {
    request: String,
}

async fn stream_file_picker(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    axum::extract::Query(query): axum::extract::Query<FilePickerQuery>,
    headers: HeaderMap,
) -> Response {
    let Ok(credential) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let identity = match authenticate(&state, &credential).await {
        Ok(identity) => identity,
        Err(cause) => return backend_error(cause),
    };
    let Some(streams) = &state.streams else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let provider = streams.provider.clone();
    match tokio::task::spawn_blocking(move || {
        provider.file_picker_info(identity, &id, &query.request)
    })
    .await
    {
        Ok(Ok(info)) => json_response(info),
        Ok(Err(cause)) => stream_file_error(cause),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[derive(serde::Deserialize)]
struct BeginFileShare {
    directory: bool,
}

async fn begin_stream_file_share(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<BeginFileShare>,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let Ok(credential) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let identity = match authenticate(&state, &credential).await {
        Ok(identity) => identity,
        Err(cause) => return backend_error(cause),
    };
    let Some(streams) = &state.streams else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let provider = streams.provider.clone();
    match tokio::task::spawn_blocking(move || {
        provider.begin_file_share(identity, &id, body.directory)
    })
    .await
    {
        Ok(Ok(reply)) => json_response(reply),
        Ok(Err(cause)) => stream_file_error(cause),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn stream_file_picker_reply(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    axum::Json(reply): axum::Json<crate::stream_files::PickerReply>,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let Ok(credential) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let identity = match authenticate(&state, &credential).await {
        Ok(identity) => identity,
        Err(cause) => return backend_error(cause),
    };
    let Some(streams) = &state.streams else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let provider = streams.provider.clone();
    match tokio::task::spawn_blocking(move || provider.file_picker_reply(identity, &id, reply))
        .await
    {
        Ok(Ok(())) => {
            let mut response = StatusCode::NO_CONTENT.into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(cause)) => stream_file_error(cause),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[derive(serde::Deserialize)]
struct StreamDragBody {
    phase: String,
    #[serde(rename = "itemId")]
    item_id: Option<String>,
    token: Option<String>,
    display: Option<u32>,
    x: Option<f64>,
    y: Option<f64>,
}

async fn stream_drag(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<StreamDragBody>,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let Ok(credential) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let identity = match authenticate(&state, &credential).await {
        Ok(identity) => identity,
        Err(cause) => return backend_error(cause),
    };
    let Some(streams) = &state.streams else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let provider = streams.provider.clone();
    let result = tokio::task::spawn_blocking(move || {
        let x = body.x.unwrap_or(0.0);
        let y = body.y.unwrap_or(0.0);
        match body.phase.as_str() {
            "start" => {
                let item = body.item_id.ok_or(rumahl_core::FileError::Invalid)?;
                provider.begin_file_drag(identity, &id, &item, body.display.unwrap_or(0), x, y)
            }
            "move" => {
                let token = body.token.ok_or(rumahl_core::FileError::Invalid)?;
                provider.move_file_drag(identity, &id, &token, x, y)
            }
            "drop" => {
                let token = body.token.ok_or(rumahl_core::FileError::Invalid)?;
                provider.drop_file_drag(identity, &id, &token, x, y)
            }
            "cancel" => {
                let token = body.token.ok_or(rumahl_core::FileError::Invalid)?;
                provider.cancel_file_drag(identity, &id, &token)?;
                Ok(serde_json::json!({"ok": true}))
            }
            _ => Err(rumahl_core::FileError::Invalid),
        }
    })
    .await;
    match result {
        Ok(Ok(reply)) => json_response(reply),
        Ok(Err(cause)) => stream_file_error(cause),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[allow(clippy::result_large_err)]
async fn installed_subapps(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let identity = match legacy_recovery_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    let Some(installation) = query
        .get("installationId")
        .and_then(|id| InstallationId::parse(id).ok())
    else {
        return error(StatusCode::BAD_REQUEST);
    };
    let (Some(apps), Some(streams)) = (state.apps.clone(), &state.streams) else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let provider = streams.provider.clone();
    match tokio::task::spawn_blocking(move || {
        match apps.stream_app(identity, &id, &installation.to_string()) {
            Ok(true) => provider
                .installed_subapps(identity.user_id, installation, &id)
                .map_err(stream_file_error),
            Ok(false) => Ok(serde_json::json!({"ready": false, "apps": []})),
            Err(cause) => Err(crate::app_error(cause)),
        }
    })
    .await
    {
        Ok(Ok(catalog)) => json_response(catalog),
        Ok(Err(response)) => response,
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn runtime_notifications(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
) -> Response {
    let Ok(credential) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let identity = match authenticate(&state, &credential).await {
        Ok(identity) => identity,
        Err(cause) => return backend_error(cause),
    };
    let Some(streams) = &state.streams else {
        return json_response(serde_json::json!({"notifications": []}));
    };
    let provider = streams.provider.clone();
    match tokio::task::spawn_blocking(move || provider.runtime_notifications(identity)).await {
        Ok(Ok(reply)) => json_response(reply),
        Ok(Err(cause)) => stream_file_error(cause),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[derive(serde::Deserialize)]
struct RuntimeNotificationReply {
    open: bool,
}

async fn remove_runtime_notification(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    axum::Json(reply): axum::Json<RuntimeNotificationReply>,
) -> Response {
    let Ok(credential) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let identity = match authenticate(&state, &credential).await {
        Ok(identity) => identity,
        Err(cause) => return backend_error(cause),
    };
    let Some(streams) = &state.streams else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let Ok(id) = uuid::Uuid::parse_str(&id) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let provider = streams.provider.clone();
    match tokio::task::spawn_blocking(move || {
        provider.remove_runtime_notification(identity, id, reply.open)
    })
    .await
    {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(cause)) => stream_file_error(cause),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn stream_subapps(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
) -> Response {
    let Ok(credential) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let identity = match authenticate(&state, &credential).await {
        Ok(identity) => identity,
        Err(cause) => return backend_error(cause),
    };
    let Some(streams) = &state.streams else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let provider = streams.provider.clone();
    match tokio::task::spawn_blocking(move || provider.runtime_subapps(identity, &id)).await {
        Ok(Ok(reply)) => json_response(reply),
        Ok(Err(cause)) => stream_file_error(cause),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[derive(serde::Deserialize)]
struct SubappLaunch {
    app: String,
}

async fn launch_stream_subapp(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<SubappLaunch>,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let Ok(credential) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let identity = match authenticate(&state, &credential).await {
        Ok(identity) => identity,
        Err(cause) => return backend_error(cause),
    };
    let Some(streams) = &state.streams else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let provider = streams.provider.clone();
    match tokio::task::spawn_blocking(move || {
        provider.launch_runtime_subapp(identity, &id, &body.app)
    })
    .await
    {
        Ok(Ok(())) => {
            let mut response = StatusCode::NO_CONTENT.into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(cause)) => stream_file_error(cause),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn stream_intents(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
) -> Response {
    let Ok(credential) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let identity = match authenticate(&state, &credential).await {
        Ok(identity) => identity,
        Err(cause) => return backend_error(cause),
    };
    let Some(streams) = &state.streams else {
        return json_response(serde_json::json!({"intents": []}));
    };
    match streams.provider.take_intents(identity, &id) {
        Ok(intents) => json_response(serde_json::json!({"intents": intents})),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[derive(serde::Deserialize)]
struct StreamDisplayQuery {
    display: Option<u32>,
}

async fn stream_window_events(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<StreamDisplayQuery>,
    headers: HeaderMap,
) -> Response {
    let Ok(credential) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let identity = match authenticate(&state, &credential).await {
        Ok(identity) => identity,
        Err(cause) => return backend_error(cause),
    };
    let Some(streams) = &state.streams else {
        return json_response(serde_json::json!({"events": []}));
    };
    // The window/OS channel is independent of the video socket: a shell that
    // only needs to know about toplevels subscribes here, and the guest
    // compositor keeps feeding its bridge even while the stream reconnects.
    let wants_events = headers
        .get(ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("text/event-stream"));
    if wants_events {
        let subscription = match streams.provider.subscribe_window_events(identity, &id) {
            Ok(subscription) => subscription,
            Err(StreamProviderError::NotFound) => return error(StatusCode::NOT_FOUND),
            Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
        };
        let mut recheck = tokio::time::interval(Duration::from_secs(30));
        recheck.tick().await;
        let display = query.display;
        let events = stream::unfold(
            (subscription, recheck, credential),
            move |(mut subscription, mut recheck, credential)| {
                let state = state.clone();
                let id = id.clone();
                async move {
                    loop {
                        tokio::select! {
                            _ = recheck.tick() => {
                                let owned = state.streams.as_ref().is_some_and(|streams| {
                                    matches!(streams.provider.resolve(identity, &id), Ok(Some(_)))
                                });
                                if !owned || !matches!(authenticate(&state, &credential).await, Ok(current) if current == identity) {
                                    return None;
                                }
                            }
                            next = subscription.recv() => match next {
                                Ok(event) if display.is_none_or(|wanted| {
                                    event.display.unwrap_or(0) == wanted
                                }) => {
                                    let payload = serde_json::json!({"events": [event]}).to_string();
                                    return Some((
                                        Ok::<_, std::convert::Infallible>(Event::default().data(payload)),
                                        (subscription, recheck, credential),
                                    ));
                                }
                                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                                Err(broadcast::error::RecvError::Closed) => return None,
                            }
                        }
                    }
                }
            },
        );
        return Sse::new(events)
            // The dev gateway drops an idle upstream after 15 s; a comment
            // every 5 s keeps the window/OS channel open between events.
            .keep_alive(
                KeepAlive::new()
                    .interval(Duration::from_secs(5))
                    .text("keep-alive"),
            )
            .into_response();
    }
    match streams
        .provider
        .take_window_events(identity, &id, query.display)
    {
        Ok(events) => json_response(serde_json::json!({"events": events})),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[derive(serde::Deserialize)]
struct WindowActionBody {
    action: String,
    #[serde(rename = "windowId")]
    window_id: String,
    state: Option<StreamWindowState>,
}

async fn stream_window_action(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<WindowActionBody>,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let Ok(credential) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let identity = match authenticate(&state, &credential).await {
        Ok(identity) => identity,
        Err(cause) => return backend_error(cause),
    };
    let Some(action) = StreamWindowAction::parse(&body.action, body.state) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(streams) = &state.streams else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    match streams
        .provider
        .window_action(identity, &id, action, &body.window_id)
    {
        Ok(()) => {
            let mut response = StatusCode::NO_CONTENT.into_response();
            secure_headers(&mut response);
            response
        }
        Err(StreamProviderError::NotFound) => error(StatusCode::NOT_FOUND),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn stream_windows(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
) -> Response {
    let Ok(credential) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let identity = match authenticate(&state, &credential).await {
        Ok(identity) => identity,
        Err(cause) => return backend_error(cause),
    };
    let Some(streams) = &state.streams else {
        return json_response(serde_json::json!({"windows": []}));
    };
    match streams.provider.windows_snapshot(identity, &id) {
        Ok(windows) => json_response(serde_json::json!({"windows": windows})),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn authorized_stream(
    state: &Arc<GatewayState>,
    headers: &HeaderMap,
    id: &str,
) -> Result<(StreamEndpoint, Zeroizing<String>, ShellIdentity), Response> {
    let credential = credential(headers).map_err(|()| error(StatusCode::UNAUTHORIZED))?;
    let identity = authenticate(state, &credential)
        .await
        .map_err(backend_error)?;
    let ticket = stream_ticket(headers).ok_or_else(|| error(StatusCode::FORBIDDEN))?;
    let streams = state
        .streams
        .as_ref()
        .ok_or_else(|| error(StatusCode::NOT_FOUND))?;
    let endpoint = streams
        .authorize(identity, id, ticket)
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE))?
        .ok_or_else(|| error(StatusCode::FORBIDDEN))?;
    Ok((endpoint, credential, identity))
}

fn device_cookie(headers: &HeaderMap) -> Option<BrowserProfileId> {
    let cookie = headers.get(COOKIE)?.to_str().ok()?;
    let mut found: Option<&str> = None;
    for pair in cookie.split(';') {
        let Some((name, value)) = pair.trim().split_once('=') else {
            continue;
        };
        if name == DEVICE_COOKIE {
            if found.is_some() {
                return None;
            }
            found = Some(value);
        }
    }
    found.and_then(BrowserProfileId::parse)
}

fn stream_ticket(headers: &HeaderMap) -> Option<&str> {
    let cookie = headers.get(COOKIE)?.to_str().ok()?;
    let preferred = if request_scheme(headers) == "http" {
        STREAM_COOKIE_HTTP
    } else {
        STREAM_COOKIE
    };
    let mut preferred_value: Option<&str> = None;
    let mut fallback_value: Option<&str> = None;
    for pair in cookie.split(';') {
        let (name, value) = pair.trim().split_once('=')?;
        if name == STREAM_COOKIE || name == STREAM_COOKIE_HTTP {
            if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            let slot = if name == preferred {
                &mut preferred_value
            } else {
                &mut fallback_value
            };
            if slot.is_some() {
                return None;
            }
            *slot = Some(value);
        }
    }
    preferred_value.or(fallback_value)
}

fn json_response(value: serde_json::Value) -> Response {
    let mut response = Response::new(Body::from(value.to_string()));
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    secure_headers(&mut response);
    response
}

async fn stream_root(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    proxy_stream_asset(&state, &id, &uri, &headers).await
}

async fn stream_asset(
    State(state): State<Arc<GatewayState>>,
    UrlPath((id, _tail)): UrlPath<(String, String)>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    proxy_stream_asset(&state, &id, &uri, &headers).await
}

/// The only query the embedded stream client may use: its two root switches,
/// each at most once. Anything else would reach the engine as an unknown
/// parameter or re-enable the worker socket the Shell deliberately avoids.
fn allowed_stream_root_query(query: &str) -> bool {
    let mut socket_worker_off = false;
    let mut css_scaling_on = false;
    let mut any = false;
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        any = true;
        match (key.as_ref(), value.as_ref()) {
            ("socket_worker", "false") if !socket_worker_off => socket_worker_off = true,
            ("useCssScaling", "true") if !css_scaling_on => css_scaling_on = true,
            _ => return false,
        }
    }
    any
}

async fn proxy_stream_asset(
    state: &Arc<GatewayState>,
    id: &str,
    uri: &Uri,
    headers: &HeaderMap,
) -> Response {
    let endpoint = match authorized_stream(state, headers, id).await {
        Ok((endpoint, _, _)) => endpoint,
        Err(response) => return response,
    };
    let prefix = frame_path(id);
    // The Shell asks the embedded client to keep its socket on the page instead
    // of a worker, where the extra connection can supersede its own primary
    // client, and to scale in CSS pixels so a HiDPI host does not force the
    // guest to a doubled resolution. Only those root flags are accepted, and
    // never on asset paths.
    let query_allowed = match uri.query() {
        None => true,
        Some(query) => uri.path() == prefix && allowed_stream_root_query(query),
    };
    if !uri.path().starts_with(&prefix) || uri.to_string().len() > 2048 || !query_allowed {
        return error(StatusCode::NOT_FOUND);
    }
    let tail = &uri.path()[prefix.len()..];
    if tail
        .split('/')
        .any(|segment| segment == ".." || segment.eq_ignore_ascii_case("%2e%2e"))
        || tail.starts_with("api/")
    {
        return error(StatusCode::NOT_FOUND);
    }
    let endpoint_uri = uri
        .path_and_query()
        .map_or_else(|| uri.path().to_owned(), ToString::to_string);
    let result = tokio::time::timeout(Duration::from_secs(10), async {
        let stream = UnixStream::connect(&endpoint.socket)
            .await
            .map_err(|_| ())?;
        let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|_| ())?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        let request = Request::builder()
            .method("GET")
            .uri(endpoint_uri)
            .header("host", "localhost")
            .header("authorization", format!("Bearer {}", endpoint.token()))
            .body(Full::new(hyper::body::Bytes::new()))
            .map_err(|_| ())?;
        let upstream = sender.send_request(request).await.map_err(|_| ())?;
        let status = upstream.status();
        let content_type = upstream.headers().get(CONTENT_TYPE).cloned();
        let body = Limited::new(upstream.into_body(), 16 * 1024 * 1024)
            .collect()
            .await
            .map_err(|_| ())?
            .to_bytes();
        Ok::<_, ()>((status, content_type, body))
    })
    .await;
    let Ok(Ok((status, content_type, body))) = result else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    if status != UpstreamStatus::OK && status != UpstreamStatus::NOT_FOUND {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    }
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    if let Some(value) = content_type {
        response.headers_mut().insert(CONTENT_TYPE, value);
    }
    response.headers_mut().insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(STREAM_FRAME_CSP),
    );
    secure_headers(&mut response);
    response
}

async fn stream_socket(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    proxy_stream_socket(state, id, headers, upgrade, "api/websockets").await
}

async fn stream_signaling_socket(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    proxy_stream_socket(state, id, headers, upgrade, "api/webrtc/signaling/").await
}

async fn proxy_stream_socket(
    state: Arc<GatewayState>,
    id: String,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
    upstream_path: &'static str,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let (endpoint, credential, identity) = match authorized_stream(&state, &headers, &id).await {
        Ok(values) => values,
        Err(response) => return response,
    };
    let upstream = match connect_stream_socket(&endpoint, upstream_path).await {
        Ok(socket) => socket,
        Err(()) => return error(StatusCode::SERVICE_UNAVAILABLE),
    };
    let inject_token = upstream_path == "api/webrtc/signaling/";
    upgrade
        .max_message_size(16 * 1024 * 1024)
        .max_frame_size(16 * 1024 * 1024)
        .on_upgrade(move |browser| {
            relay_stream(
                browser,
                upstream,
                state,
                credential,
                identity,
                endpoint,
                inject_token,
            )
        })
        .into_response()
}

/// The engine's transport inventory, so the Shell can choose WebRTC or
/// WebSockets at runtime instead of hardcoding an address or a mode. Only the
/// exact status path is proxied; every other engine API path stays blocked.
async fn stream_status(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    proxy_stream_api(&state, &id, &uri, &headers, "api/status").await
}

/// The engine's TURN configuration: the page fetches it before opening a
/// peer connection, as it would directly against the engine. The credential is
/// short-lived and scoped to this session; the platform keeps the engine
/// session token itself server-side.
async fn stream_turn(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    proxy_stream_api(&state, &id, &uri, &headers, "api/turn").await
}

async fn proxy_stream_api(
    state: &Arc<GatewayState>,
    id: &str,
    uri: &Uri,
    headers: &HeaderMap,
    tail: &str,
) -> Response {
    let prefix = frame_path(id);
    let expected = format!("{prefix}{tail}");
    if uri.path() != expected || uri.to_string().len() > 256 {
        return error(StatusCode::NOT_FOUND);
    }
    let endpoint = match authorized_stream(state, headers, id).await {
        Ok((endpoint, _, _)) => endpoint,
        Err(response) => return response,
    };
    let endpoint_uri = uri
        .path_and_query()
        .map_or_else(|| uri.path().to_owned(), ToString::to_string);
    let result = tokio::time::timeout(Duration::from_secs(10), async {
        let stream = UnixStream::connect(&endpoint.socket)
            .await
            .map_err(|_| ())?;
        let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|_| ())?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        let request = Request::builder()
            .method("GET")
            .uri(endpoint_uri)
            .header("host", "localhost")
            .header("authorization", format!("Bearer {}", endpoint.token()))
            .body(Full::new(hyper::body::Bytes::new()))
            .map_err(|_| ())?;
        let upstream = sender.send_request(request).await.map_err(|_| ())?;
        let status = upstream.status();
        let content_type = upstream.headers().get(CONTENT_TYPE).cloned();
        let body = Limited::new(upstream.into_body(), 64 * 1024)
            .collect()
            .await
            .map_err(|_| ())?
            .to_bytes();
        Ok::<_, ()>((status, content_type, body))
    })
    .await;
    let Ok(Ok((status, content_type, body))) = result else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    if status != UpstreamStatus::OK {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    }
    let mut response = Response::new(Body::from(body));
    if let Some(value) = content_type {
        response.headers_mut().insert(CONTENT_TYPE, value);
    }
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    secure_headers(&mut response);
    response
}

async fn connect_stream_socket(
    endpoint: &StreamEndpoint,
    upstream_path: &str,
) -> Result<tokio_tungstenite::WebSocketStream<UnixStream>, ()> {
    use tungstenite::client::IntoClientRequest;

    let url = format!(
        "ws://localhost{}{}?token={}",
        frame_path(&endpoint.id),
        upstream_path,
        endpoint.token()
    );
    let mut request = url.into_client_request().map_err(|_| ())?;
    request
        .headers_mut()
        .insert(ORIGIN, HeaderValue::from_static("http://localhost"));
    let stream = tokio::time::timeout(
        Duration::from_secs(5),
        UnixStream::connect(&endpoint.socket),
    )
    .await
    .map_err(|_| ())?
    .map_err(|_| ())?;
    let (socket, _) = tokio::time::timeout(
        Duration::from_secs(5),
        tokio_tungstenite::client_async(request, stream),
    )
    .await
    .map_err(|_| ())?
    .map_err(|_| ())?;
    Ok(socket)
}

/// Add the engine session token to the browser's WebRTC hello, in the gateway,
/// so the credential stays server-side. A hello that already carries one is
/// left alone; the engine then validates it as usual.
fn with_signaling_token(text: &str, token: &str) -> Option<String> {
    let rest = text.strip_prefix("HELLO client ")?;
    let mut hello: serde_json::Map<String, serde_json::Value> = serde_json::from_str(rest).ok()?;
    if hello.contains_key("client_token") {
        return None;
    }
    hello.insert(
        "client_token".into(),
        serde_json::Value::String(token.to_owned()),
    );
    Some(format!("HELLO client {}", serde_json::Value::Object(hello)))
}

async fn relay_stream(
    mut browser: WebSocket,
    mut upstream: tokio_tungstenite::WebSocketStream<UnixStream>,
    state: Arc<GatewayState>,
    credential: Zeroizing<String>,
    identity: ShellIdentity,
    endpoint: StreamEndpoint,
    inject_token: bool,
) {
    let mut recheck = tokio::time::interval(Duration::from_secs(30));
    recheck.tick().await;
    loop {
        tokio::select! {
            _ = recheck.tick() => {
                let active = authenticate(&state, &credential).await == Ok(identity)
                    && state.streams.as_ref().is_some_and(|streams| {
                        streams.provider.resolve(identity, &endpoint.id).ok().flatten()
                            .is_some_and(|current| current.socket == endpoint.socket
                                && current.token() == endpoint.token())
                    });
                if !active { break; }
            }
            message = browser.recv() => {
                let Some(Ok(message)) = message else { break; };
                let upstream_message = match message {
                    Message::Text(text) => {
                        let text = if inject_token {
                            with_signaling_token(&text, endpoint.token())
                                .unwrap_or_else(|| text.to_string())
                        } else {
                            text.to_string()
                        };
                        tungstenite::Message::Text(text.into())
                    }
                    Message::Binary(bytes) => tungstenite::Message::Binary(bytes),
                    Message::Ping(bytes) => tungstenite::Message::Ping(bytes),
                    Message::Pong(bytes) => tungstenite::Message::Pong(bytes),
                    Message::Close(_) => break,
                };
                if upstream.send(upstream_message).await.is_err() { break; }
            }
            message = upstream.next() => {
                let Some(Ok(message)) = message else { break; };
                let browser_message = match message {
                    tungstenite::Message::Text(text) => Message::Text(text.to_string().into()),
                    tungstenite::Message::Binary(bytes) => Message::Binary(bytes),
                    tungstenite::Message::Ping(bytes) => Message::Ping(bytes),
                    tungstenite::Message::Pong(bytes) => Message::Pong(bytes),
                    tungstenite::Message::Close(_) => break,
                    tungstenite::Message::Frame(_) => continue,
                };
                if browser.send(browser_message).await.is_err() { break; }
            }
        }
    }
    let _ = upstream.send(tungstenite::Message::Close(None)).await;
    let _ = browser.send(Message::Close(None)).await;
}

async fn events(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let Ok(credential) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let identity = match authenticate(&state, &credential).await {
        Ok(identity) => identity,
        Err(error) => return backend_error(error),
    };
    let subscriber = state.events.subscribe();
    upgrade
        .max_message_size(1024)
        .max_frame_size(1024)
        .on_upgrade(move |socket| drive_events(socket, state, credential, identity, subscriber))
        .into_response()
}

async fn drive_events(
    mut socket: WebSocket,
    state: Arc<GatewayState>,
    credential: Zeroizing<String>,
    identity: ShellIdentity,
    mut subscriber: broadcast::Receiver<ShellEventMessage>,
) {
    let mut recheck = tokio::time::interval(Duration::from_secs(30));
    recheck.tick().await;
    loop {
        tokio::select! {
            _ = recheck.tick() => {
                match authenticate(&state, &credential).await {
                    Ok(current) if current == identity => {},
                    Err(ShellBackendError::Unauthorized) => {
                        let _ = socket.send(Message::Text(ShellEvent::session_revoked().to_json().into())).await;
                        break;
                    }
                    _ => break,
                }
            }
            next = subscriber.recv() => match next {
                Ok(message) => {
                    let (target, event) = match message {
                        ShellEventMessage::ForUser(user_id, event) => (Some(user_id), event),
                        ShellEventMessage::ForAll(event) => (None, event),
                    };
                    if target.is_some_and(|user_id| user_id != identity.user_id) {
                        // Targeted at another account; not for this socket.
                    } else {
                        match authenticate(&state, &credential).await {
                            Ok(current) if current == identity => {},
                            Err(ShellBackendError::Unauthorized) => {
                                let _ = socket.send(Message::Text(ShellEvent::session_revoked().to_json().into())).await;
                                break;
                            }
                            _ => break,
                        }
                        let revoke = matches!(event, ShellEvent::SessionRevoked { .. });
                        if socket.send(Message::Text(event.to_json().into())).await.is_err() { break; }
                        if revoke { break; }
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) | Err(broadcast::error::RecvError::Closed) => break,
            },
            message = socket.recv() => {
                match message {
                    Some(Ok(Message::Ping(payload)))
                        if socket.send(Message::Pong(payload.clone())).await.is_err() => break,
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => {},
                }
            }
        }
    }
    let _ = socket.send(Message::Close(None)).await;
}

fn audit_event_json(event: &rumahl_core::AuditEvent) -> serde_json::Value {
    serde_json::json!({
        "sequence": event.sequence,
        "at": event.at.as_seconds(),
        "actor": event.actor.encode(),
        "action": event.action.as_str(),
        "outcome": event.outcome.as_str(),
        "target": event.target,
    })
}

async fn legacy_recovery_identity(
    state: &Arc<GatewayState>,
    headers: &HeaderMap,
) -> Result<ShellIdentity, Response> {
    match credential(headers) {
        Ok(token) => authenticate(state, &token).await.map_err(backend_error),
        Err(_) => Err(error(StatusCode::UNAUTHORIZED)),
    }
}

#[derive(Clone)]
enum RecoveryCaller {
    Password { token: Zeroizing<String> },
    Os(ShellIdentity),
}

impl RecoveryCaller {
    fn scope(&self) -> crate::AppAccessScope {
        match self {
            Self::Password { .. } => crate::AppAccessScope::Recovery,
            Self::Os(identity) => crate::AppAccessScope::User(*identity),
        }
    }

    fn audit_actor(&self) -> rumahl_core::AuditActor {
        match self {
            Self::Password { .. } => rumahl_core::AuditActor::Os,
            Self::Os(identity) => rumahl_core::AuditActor::User(identity.user_id),
        }
    }

    fn insert_host_auth(&self, object: &mut serde_json::Map<String, serde_json::Value>) {
        match self {
            Self::Password { token } => {
                object.insert("userId".into(), serde_json::json!("recovery-password"));
                object.insert("rreToken".into(), serde_json::json!(token.as_str()));
            }
            Self::Os(identity) => {
                object.insert(
                    "userId".into(),
                    serde_json::json!(identity.user_id.to_string()),
                );
            }
        }
    }
}

pub(crate) fn recovery_cookie(headers: &HeaderMap) -> Option<String> {
    let mut header_values = headers.get_all(COOKIE).iter();
    let header = header_values.next()?.to_str().ok()?;
    if header_values.next().is_some() {
        return None;
    }
    let preferred = if request_scheme(headers) == "http" {
        "rumahl_rre"
    } else {
        crate::RECOVERY_COOKIE
    };
    let mut preferred_value: Option<String> = None;
    let mut fallback_value: Option<String> = None;
    for pair in header.split(';') {
        let Some((name, value)) = pair.trim().split_once('=') else {
            continue;
        };
        if name != crate::RECOVERY_COOKIE && name != "rumahl_rre" {
            continue;
        }
        if value.is_empty()
            || value.len() > 256
            || !value.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_')
            })
        {
            return None;
        }
        let slot = if name == preferred {
            &mut preferred_value
        } else {
            &mut fallback_value
        };
        if slot.is_some() {
            return None;
        }
        *slot = Some(value.to_owned());
    }
    preferred_value.or(fallback_value)
}

async fn recovery_caller_inner(
    state: &Arc<GatewayState>,
    headers: &HeaderMap,
    allow_os_session: bool,
) -> Result<RecoveryCaller, Response> {
    if let Some(auth) = &state.recovery_auth {
        if let Some(token) = recovery_cookie(headers) {
            match auth.verify_session(&token) {
                Ok(true) => {
                    return Ok(RecoveryCaller::Password {
                        token: Zeroizing::new(token),
                    });
                }
                Ok(false) if allow_os_session => {
                    // A stale RRE cookie must not block an active owner/admin
                    // OS session on maintenance routes.
                }
                Ok(false) => return Err(error(StatusCode::UNAUTHORIZED)),
                Err(crate::RecoveryAuthError::NotConfigured) => {
                    return Err(recovery_json_error(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "recovery-password-not-configured",
                        None,
                    ));
                }
                Err(_) => {
                    return Err(recovery_json_error(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "recovery-auth-unavailable",
                        None,
                    ));
                }
            }
        }
        if !allow_os_session {
            return Err(error(StatusCode::UNAUTHORIZED));
        }
    }
    legacy_recovery_identity(state, headers)
        .await
        .map(RecoveryCaller::Os)
}

async fn recovery_caller(
    state: &Arc<GatewayState>,
    headers: &HeaderMap,
) -> Result<RecoveryCaller, Response> {
    recovery_caller_inner(state, headers, false).await
}

/// Shell features (Activity Manager, event monitor, app logs, emergency
/// center) use the normal signed-in OS session in user scope. The privileged
/// recovery-only surfaces keep using the independent RRE password.
async fn recovery_or_shell_caller(
    state: &Arc<GatewayState>,
    headers: &HeaderMap,
) -> Result<RecoveryCaller, Response> {
    recovery_caller_inner(state, headers, true).await
}

fn recovery_json_error(
    status: StatusCode,
    code: &'static str,
    retry_after: Option<u64>,
) -> Response {
    let mut response = axum::Json(serde_json::json!({"error": code})).into_response();
    *response.status_mut() = status;
    if let Some(seconds) = retry_after
        && let Ok(value) = HeaderValue::from_str(&seconds.to_string())
    {
        response.headers_mut().insert("retry-after", value);
    }
    secure_headers(&mut response);
    response
}

/// Public authentication state for the standalone recovery page. Never reveals
/// whether a password file exists beyond the boolean the page needs for setup
/// diagnostics.
async fn recovery_auth_status(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
) -> Response {
    let (configured, authenticated, locked_seconds, legacy) =
        if let Some(auth) = &state.recovery_auth {
            let configured = auth.is_configured();
            let authenticated = if configured {
                recovery_cookie(&headers)
                    .and_then(|token| auth.verify_session(&token).ok())
                    .unwrap_or(false)
            } else {
                false
            };
            (
                configured,
                authenticated,
                auth.lockout_status().unwrap_or(0),
                false,
            )
        } else {
            let authenticated = legacy_recovery_identity(&state, &headers).await.is_ok();
            (true, authenticated, 0, true)
        };
    let boot_recovery = crate::recovery_tools::recovery_boot();
    let mut response = axum::Json(serde_json::json!({
        "recoveryVersion": 1,
        "configured": configured,
        "authenticated": authenticated,
        "lockedSeconds": locked_seconds,
        "legacy": legacy,
        "mode": if boot_recovery { "boot" } else { "live" },
        "bootRecovery": boot_recovery,
        "fullAccess": boot_recovery,
        "rootTerminal": boot_recovery,
        "emergency": false,
    }))
    .into_response();
    secure_headers(&mut response);
    response
}

async fn recovery_auth_login(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return recovery_json_error(StatusCode::FORBIDDEN, "forbidden", None);
    }
    if body.len() > 4096 {
        return recovery_json_error(StatusCode::PAYLOAD_TOO_LARGE, "request-too-large", None);
    }
    if headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return recovery_json_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported-media-type",
            None,
        );
    }
    let Some(auth) = state.recovery_auth.clone() else {
        return recovery_json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "recovery-password-not-configured",
            None,
        );
    };
    if !auth.is_configured() {
        return recovery_json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "recovery-password-not-configured",
            None,
        );
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return recovery_json_error(StatusCode::BAD_REQUEST, "invalid-request", None);
    };
    let Some(object) = value.as_object() else {
        return recovery_json_error(StatusCode::BAD_REQUEST, "invalid-request", None);
    };
    if object.len() != 1 {
        return recovery_json_error(StatusCode::BAD_REQUEST, "invalid-request", None);
    }
    let Some(password) = object.get("password").and_then(serde_json::Value::as_str) else {
        return recovery_json_error(StatusCode::BAD_REQUEST, "invalid-request", None);
    };
    if password.is_empty() || password.len() > 4096 {
        return recovery_json_error(StatusCode::BAD_REQUEST, "invalid-request", None);
    }
    let Ok(permit) = state.login_slots.clone().try_acquire_owned() else {
        return recovery_json_error(StatusCode::TOO_MANY_REQUESTS, "too-many-attempts", Some(1));
    };
    let auth_for_work = auth.clone();
    let password = Zeroizing::new(password.to_owned());
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        auth_for_work.verify_password(password.as_str())
    })
    .await;
    match result {
        Ok(Ok(())) => {
            let Ok((token, lifetime)) = auth.issue_session() else {
                return recovery_json_error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "recovery-auth-unavailable",
                    None,
                );
            };
            record_audit(
                &state,
                rumahl_core::AuditActor::Os,
                rumahl_core::AuditAction::Maintenance,
                rumahl_core::AuditOutcome::Success,
                Some("recovery sign-in"),
            );
            let mut response = StatusCode::NO_CONTENT.into_response();
            let cookie = if request_scheme(&headers) == "http" {
                format!("rumahl_rre={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={lifetime}")
            } else {
                format!(
                    "{}={token}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age={lifetime}",
                    crate::RECOVERY_COOKIE
                )
            };
            if let Ok(cookie) = HeaderValue::from_str(&cookie) {
                response.headers_mut().insert(SET_COOKIE, cookie);
            }
            let stale = if request_scheme(&headers) == "http" {
                "__Host-rumahl_rre=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0"
            } else {
                "rumahl_rre=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0"
            };
            if let Ok(stale) = HeaderValue::from_str(stale) {
                response.headers_mut().append(SET_COOKIE, stale);
            }
            secure_headers(&mut response);
            response
        }
        Ok(Err(crate::RecoveryAuthError::Invalid)) => {
            recovery_json_error(StatusCode::UNAUTHORIZED, "invalid-recovery-password", None)
        }
        Ok(Err(crate::RecoveryAuthError::Throttled { retry_after })) => recovery_json_error(
            StatusCode::TOO_MANY_REQUESTS,
            "too-many-attempts",
            Some(retry_after),
        ),
        Ok(Err(crate::RecoveryAuthError::NotConfigured)) => recovery_json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "recovery-password-not-configured",
            None,
        ),
        Ok(Err(crate::RecoveryAuthError::Unavailable)) | Err(_) => recovery_json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "recovery-auth-unavailable",
            None,
        ),
    }
}

async fn recovery_lock(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if !state.config.accepts_origin(&headers) {
        return recovery_json_error(StatusCode::FORBIDDEN, "forbidden", None);
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    let cleared = if request_scheme(&headers) == "http" {
        "rumahl_rre=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0"
    } else {
        "__Host-rumahl_rre=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0"
    };
    response
        .headers_mut()
        .insert(SET_COOKIE, HeaderValue::from_static(cleared));
    let stale = if request_scheme(&headers) == "http" {
        "__Host-rumahl_rre=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0"
    } else {
        "rumahl_rre=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0"
    };
    response
        .headers_mut()
        .append(SET_COOKIE, HeaderValue::from_static(stale));
    secure_headers(&mut response);
    response
}

async fn recovery_status(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if let Err(response) = recovery_caller(&state, &headers).await {
        return response;
    }
    recovery_status_response(&state)
}

fn recovery_status_response(state: &Arc<GatewayState>) -> Response {
    let sensors = crate::sensors::read_sensors();
    let last = state
        .audit
        .as_ref()
        .and_then(|audit| audit.recent_system(1).ok())
        .and_then(|events| events.first().map(|event| event.sequence))
        .unwrap_or(0);
    let audit = if state.audit.is_some() {
        "ok"
    } else {
        "disabled"
    };
    let renderer = if state.config.ssr_socket.exists() {
        "ok"
    } else {
        "error"
    };
    let apps = if state.apps.is_none() {
        "disabled"
    } else {
        match std::env::var_os("RUMAHL_RUNTIME_CONTROL_SOCKET") {
            Some(path) if std::path::Path::new(&path).exists() => "ok",
            Some(_) => "warning",
            None => "disabled",
        }
    };
    let checks = serde_json::json!([
        {"id": "platform", "state": "ok"},
        {"id": "renderer", "state": renderer},
        {"id": "audit", "state": audit},
        {"id": "apps", "state": apps},
        {"id": "sensors", "state": sensors.level},
    ]);
    // Overall verdict: a failed renderer or sensor error is critical; any
    // missing or stopped subsystem warns.
    let level = if sensors.level == "error" || renderer == "error" {
        "error"
    } else if sensors.level == "warning" || renderer != "ok" || audit == "disabled" || apps != "ok"
    {
        "warning"
    } else {
        "information"
    };
    let boot_recovery = crate::recovery_tools::recovery_boot();
    let mut response = axum::Json(serde_json::json!({
        "recoveryVersion": 1,
        "ok": level == "information",
        "level": level,
        "now": now_seconds(),
        "lastAuditSequence": last,
        "checks": checks,
        "mode": if boot_recovery { "boot" } else { "live" },
        "bootRecovery": boot_recovery,
        "emergency": false,
    }))
    .into_response();
    secure_headers(&mut response);
    response
}

async fn recovery_audit(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let caller = match recovery_or_shell_caller(&state, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let include_api = match query.get("includeApi").map(String::as_str) {
        None | Some("false") => false,
        Some("true") => {
            if let RecoveryCaller::Os(identity) = caller
                && !administrator(&state, identity.user_id).await
            {
                return error(StatusCode::FORBIDDEN);
            }
            true
        }
        Some(_) => return error(StatusCode::BAD_REQUEST),
    };
    let mut filter = rumahl_core::AuditQuery {
        limit: query
            .get("limit")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(100)
            .min(500),
        offset: query
            .get("offset")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(0),
        skip_api_activity: !include_api,
        ..Default::default()
    };
    if let Some(value) = query.get("action") {
        match rumahl_core::AuditAction::parse(value) {
            Ok(action) => filter.action = Some(action),
            Err(_) => return error(StatusCode::BAD_REQUEST),
        }
    }
    if let Some(value) = query.get("actor") {
        match rumahl_core::AuditActor::decode(value) {
            Ok(actor) => filter.actor = Some(actor),
            Err(_) => return error(StatusCode::BAD_REQUEST),
        }
    }
    if let Some(value) = query.get("outcome") {
        match rumahl_core::AuditOutcome::parse(value) {
            Ok(outcome) => filter.outcome = Some(outcome),
            Err(_) => return error(StatusCode::BAD_REQUEST),
        }
    }
    if let Some(value) = query.get("target") {
        if value.is_empty() || value.len() > rumahl_core::MAX_TARGET_BYTES {
            return error(StatusCode::BAD_REQUEST);
        }
        filter.target = Some(value.clone());
    }
    if let Some(value) = query.get("since") {
        match value.parse::<u64>() {
            Ok(seconds) => filter.since = Some(rumahl_core::UnixTimestamp::from_seconds(seconds)),
            Err(_) => return error(StatusCode::BAD_REQUEST),
        }
    }
    let Some(audit) = &state.audit else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let events = match audit.query_system(&filter) {
        Ok(events) => events,
        Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
    };
    let next =
        (filter.limit > 0 && events.len() == filter.limit).then(|| filter.offset + events.len());
    let events: Vec<_> = events.iter().map(audit_event_json).collect();
    let mut response = axum::Json(serde_json::json!({
        "recoveryVersion": 1,
        "events": events,
        "nextOffset": next,
    }))
    .into_response();
    secure_headers(&mut response);
    response
}

fn recovery_catalog_json(app: crate::CatalogApp) -> serde_json::Value {
    serde_json::json!({
        "id": app.id,
        "installationId": app.installation_id.to_string(),
        "title": app.title,
        "version": app.version,
        "launchable": app.launchable,
        "background": app.background,
        "capabilities": app.capabilities,
        "systemCapabilities": app.system_capabilities,
        "runtime": app.runtime,
        "lifecycle": app.lifecycle,
        "connectors": app.connectors,
        "system": app.system,
    })
}

async fn recovery_apps(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let caller = match recovery_caller(&state, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let scope = caller.scope();
    match tokio::task::spawn_blocking(move || apps.scoped_catalog(scope)).await {
        Ok(Ok(apps)) => {
            let apps: Vec<_> = apps.into_iter().map(recovery_catalog_json).collect();
            let mut response =
                axum::Json(serde_json::json!({"catalogVersion": 1, "apps": apps})).into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn recovery_app_runtime(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let caller = match recovery_caller(&state, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let Some(installation) = query.get("installationId").cloned() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if query.len() != 1 {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let scope = caller.scope();
    match tokio::task::spawn_blocking(move || {
        apps.scoped_runtime(scope, &id, &installation, crate::RuntimeAction::Status)
    })
    .await
    {
        Ok(Ok(state)) => {
            let mut response = axum::Json(serde_json::json!({
                "recoveryVersion": 1,
                "state": state.as_str(),
            }))
            .into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn recovery_app_runtime_action(
    State(state): State<Arc<GatewayState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    if body.len() > 1024 {
        return error(StatusCode::PAYLOAD_TOO_LARGE);
    }
    if headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let caller = match recovery_caller(&state, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(object) = value.as_object() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if object.len() != 2
        || object
            .keys()
            .any(|key| !matches!(key.as_str(), "action" | "installationId"))
    {
        return error(StatusCode::BAD_REQUEST);
    }
    let action = match object.get("action").and_then(serde_json::Value::as_str) {
        Some("start") => crate::RuntimeAction::Start,
        Some("stop") => crate::RuntimeAction::Stop,
        _ => return error(StatusCode::BAD_REQUEST),
    };
    let Some(installation) = object
        .get("installationId")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.is_empty() && value.len() <= 200)
        .map(str::to_owned)
    else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let scope = caller.scope();
    let actor = caller.audit_actor();
    let audit_id = id.clone();
    match tokio::task::spawn_blocking(move || {
        apps.scoped_runtime(scope, &id, &installation, action)
    })
    .await
    {
        Ok(Ok(runtime)) => {
            record_audit(
                &state,
                actor,
                match action {
                    crate::RuntimeAction::Start => rumahl_core::AuditAction::AppRuntimeStarted,
                    _ => rumahl_core::AuditAction::AppRuntimeStopped,
                },
                rumahl_core::AuditOutcome::Success,
                Some(audit_id.as_str()),
            );
            let mut response = axum::Json(serde_json::json!({
                "recoveryVersion": 1,
                "state": runtime.as_str(),
            }))
            .into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(error)) => crate::app_error(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn recovery_components(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = recovery_or_shell_caller(&state, &headers).await {
        return response;
    }
    let renderer = if state.config.ssr_socket.exists() {
        "running"
    } else {
        "stopped"
    };
    let apps = if state.apps.is_none() {
        "disabled"
    } else {
        match std::env::var_os("RUMAHL_RUNTIME_CONTROL_SOCKET") {
            Some(path) if std::path::Path::new(&path).exists() => "running",
            _ => "stopped",
        }
    };
    let mut response = axum::Json(serde_json::json!({
        "recoveryVersion": 1,
        "components": [
            {"id": "shell", "kind": "client", "state": "running", "restartable": false, "core": true},
            {"id": "platform", "kind": "service", "state": "running", "restartable": false, "core": true, "usage": crate::sensors::read_platform_usage()},
            {"id": "renderer", "kind": "service", "state": renderer, "restartable": false, "core": true},
            {"id": "audit", "kind": "store", "state": if state.audit.is_some() { "running" } else { "disabled" }, "restartable": false, "core": true},
            {"id": "apps", "kind": "supervisor", "state": apps, "restartable": false, "core": true},
            {"id": "monitor", "kind": "monitor", "state": "running", "restartable": false, "core": true},
            {"id": "diagnostics", "kind": "diagnostics", "state": "running", "restartable": false, "core": true},
            {"id": "accounts", "kind": "service", "state": if std::path::Path::new("/run/rumahl-host-config/control.sock").exists() { "running" } else { "disabled" }, "restartable": false, "core": true},
            {"id": "updates", "kind": "service", "state": if crate::system_updates::disabled().is_none() { "running" } else { "disabled" }, "restartable": false, "core": false},
        ],
    }))
    .into_response();
    secure_headers(&mut response);
    response
}

async fn recovery_sensors(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if let Err(response) = recovery_or_shell_caller(&state, &headers).await {
        return response;
    }
    let mut response = axum::Json(crate::sensors::read_sensors()).into_response();
    secure_headers(&mut response);
    response
}

async fn recovery_storage(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if let Err(response) = recovery_caller(&state, &headers).await {
        return response;
    }
    let mut response = axum::Json(crate::sensors::read_storage()).into_response();
    secure_headers(&mut response);
    response
}

/// Detects concrete problems the recovery environment can help resolve.
async fn recovery_diagnostics(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
) -> Response {
    let caller = match recovery_caller(&state, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let mut problems: Vec<serde_json::Value> = Vec::new();
    if state.audit.is_none() {
        problems.push(serde_json::json!({
            "id": "audit", "severity": "warning",
            "title": "The activity log is disabled",
            "detail": "The audit store is not available, so actions cannot be recorded.",
            "fix": null
        }));
    }
    if state.apps.is_none() {
        problems.push(serde_json::json!({
            "id": "apps", "severity": "warning",
            "title": "The app runtime is unavailable",
            "detail": "Installed applications cannot be started because the runtime supervisor is not connected.",
            "fix": null
        }));
    }
    if let Some(apps) = state.apps.clone() {
        let scope = caller.scope();
        let checks = tokio::task::spawn_blocking(move || {
            let catalog = apps.scoped_catalog(scope)?;
            let mut checks = Vec::new();
            for app in catalog
                .into_iter()
                .filter(|app| app.runtime == "container" && app.lifecycle == "always-on")
            {
                let status = apps.scoped_runtime(
                    scope,
                    &app.id,
                    &app.installation_id.to_string(),
                    crate::RuntimeAction::Status,
                );
                if !matches!(status, Ok(crate::RuntimeState::Running)) {
                    checks.push(serde_json::json!({
                        "id": "app-service", "severity": "warning",
                        "title": app.title,
                        "detail": if status.is_ok() { "Always-on service is stopped" } else { "Service status unavailable or denied" },
                        "fix": if status.is_ok() { Some("self-heal") } else { None },
                    }));
                }
            }
            Ok::<_, crate::AppAccessError>(checks)
        })
        .await;
        match checks {
            Ok(Ok(checks)) => problems.extend(checks),
            _ => problems.push(serde_json::json!({
                "id": "app-check", "severity": "warning",
                "title": "App services could not be checked",
                "detail": "Catalog access is unavailable or denied.", "fix": null,
            })),
        }
    }
    let sensors = crate::sensors::read_sensors();
    match sensors.level {
        "error" => problems.push(serde_json::json!({
            "id": "sensors", "severity": "error",
            "title": "Critical resource pressure",
            "detail": "CPU load, memory or temperature is at a critical level.",
            "fix": null
        })),
        "warning" => problems.push(serde_json::json!({
            "id": "sensors", "severity": "warning",
            "title": "High resource pressure",
            "detail": "A resource is running high and should be watched.",
            "fix": null
        })),
        _ => {}
    }
    let storage = crate::sensors::read_storage();
    if let (Some(level), Some(percent)) = (Some(storage.level), storage.percent)
        && (storage.level == "error" || storage.level == "warning")
    {
        problems.push(serde_json::json!({
            "id": "storage", "severity": level,
            "title": if storage.level == "error" { "The disk is almost full" } else { "The disk is filling up" },
            "detail": format!("The root filesystem is {percent:.0}% full."),
            "fix": "open-storage"
        }));
    }
    // Apps that crashed or became unresponsive recently (from the audit log).
    if let Some(audit) = &state.audit
        && let Ok(events) = audit.recent_system(200)
    {
        let mut crashed: Vec<String> = Vec::new();
        for event in &events {
            if matches!(
                event.action,
                rumahl_core::AuditAction::AppCrashed | rumahl_core::AuditAction::AppUnresponsive
            ) && let Some(target) = event.target.as_ref()
                && !crashed.contains(target)
            {
                crashed.push(target.clone());
            }
        }
        if !crashed.is_empty() {
            let severity = if crashed.len() >= 3 {
                "error"
            } else {
                "warning"
            };
            problems.push(serde_json::json!({
                "id": "app-crashes", "severity": severity,
                "title": format!("{} app(s) stopped unexpectedly", crashed.len()),
                "detail": crashed.join(", "),
                "fix": "restart-apps"
            }));
            if crashed.len() >= 3 {
                problems.push(serde_json::json!({
                    "id": "safe-mode", "severity": "warning",
                    "title": "Repeated app crashes",
                    "detail": "Safe mode keeps third-party apps stopped so the system can stabilise.",
                    "fix": "open-settings"
                }));
            }
        }
    }
    let mut response = axum::Json(serde_json::json!({ "problems": problems })).into_response();
    secure_headers(&mut response);
    response
}

/// Network interfaces, addresses, default gateway and resolvers. Read-only.
async fn recovery_network(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if let Err(response) = recovery_caller(&state, &headers).await {
        return response;
    }
    let data = tokio::task::spawn_blocking(crate::recovery_tools::read_network)
        .await
        .unwrap_or_else(|_| serde_json::json!({
            "recoveryVersion": 1, "interfaces": [], "gateway": null, "dns": [], "level": "warning",
        }));
    let mut response = axum::Json(data).into_response();
    secure_headers(&mut response);
    response
}

/// Active connectivity probes (gateway, resolver, public internet). Read-only.
async fn recovery_network_test(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let caller = match recovery_caller(&state, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let data = tokio::task::spawn_blocking(crate::recovery_tools::run_network_test)
        .await
        .unwrap_or_else(|_| serde_json::json!({ "recoveryVersion": 1, "ok": false, "checks": [] }));
    record_audit(
        &state,
        caller.audit_actor(),
        rumahl_core::AuditAction::Maintenance,
        rumahl_core::AuditOutcome::Success,
        Some("network-test"),
    );
    let mut response = axum::Json(data).into_response();
    secure_headers(&mut response);
    response
}

/// Recent platform or whole-system log lines, newest first.
async fn recovery_logs(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = recovery_caller(&state, &headers).await {
        return response;
    }
    let source = match query
        .get("source")
        .map(String::as_str)
        .unwrap_or("platform")
    {
        "system" => "system",
        "platform" => "platform",
        _ => return error(StatusCode::BAD_REQUEST),
    };
    let level = match query.get("level").map(String::as_str) {
        None | Some("") | Some("all") => None,
        Some("error") => Some("error"),
        Some("warning") => Some("warning"),
        Some("critical") => Some("critical"),
        _ => return error(StatusCode::BAD_REQUEST),
    };
    let limit = query
        .get("limit")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(150)
        .clamp(1, 500);
    let offset = query
        .get("offset")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0)
        .min(5000);
    let data = tokio::task::spawn_blocking(move || {
        crate::recovery_tools::read_logs(source, level, limit, offset)
    })
    .await
    .unwrap_or_else(
        |_| serde_json::json!({ "recoveryVersion": 1, "available": false, "entries": [] }),
    );
    let mut response = axum::Json(data).into_response();
    secure_headers(&mut response);
    response
}

/// App crash, unresponsiveness and launch-failure history from the audit log.
async fn recovery_crashes(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if let Err(response) = recovery_caller(&state, &headers).await {
        return response;
    }
    let settings = crate::recovery_settings::load(state.state_dir.as_deref());
    let mut apps: Vec<serde_json::Value> = Vec::new();
    if let Some(audit) = &state.audit
        && let Ok(events) = audit.recent_system(500)
    {
        let mut index: BTreeMap<String, (u64, u64, u64, u64, String)> = BTreeMap::new();
        for event in &events {
            let (bucket, action) = match event.action {
                rumahl_core::AuditAction::AppCrashed => (0, "app-crashed"),
                rumahl_core::AuditAction::AppUnresponsive => (1, "app-unresponsive"),
                rumahl_core::AuditAction::AppLaunchFailed => (2, "app-launch-failed"),
                _ => continue,
            };
            let Some(target) = event.target.clone() else {
                continue;
            };
            let entry = index.entry(target).or_insert((0, 0, 0, 0, String::new()));
            match bucket {
                0 => entry.0 += 1,
                1 => entry.1 += 1,
                _ => entry.2 += 1,
            }
            entry.3 = entry.3.max(event.at.as_seconds());
            if entry.4.is_empty() {
                entry.4 = action.to_owned();
            }
        }
        apps = index
            .into_iter()
            .map(
                |(app_id, (crashes, unresponsive, launch_failed, last, _))| {
                    serde_json::json!({
                        "appId": app_id,
                        "crashes": crashes,
                        "unresponsive": unresponsive,
                        "launchFailed": launch_failed,
                        "last": last,
                    })
                },
            )
            .collect();
        apps.sort_by(|a, b| b["last"].as_u64().cmp(&a["last"].as_u64()));
    }
    let mut response = axum::Json(serde_json::json!({
        "recoveryVersion": 1,
        "apps": apps,
        "disabled": settings.disabled_apps,
    }))
    .into_response();
    secure_headers(&mut response);
    response
}

/// Failed units and boot errors explaining why recovery may be needed.
async fn recovery_boot(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if let Err(response) = recovery_caller(&state, &headers).await {
        return response;
    }
    let data = tokio::task::spawn_blocking(crate::recovery_tools::read_boot)
        .await
        .unwrap_or_else(|_| {
            serde_json::json!({
                "recoveryVersion": 1, "failedUnits": [], "errors": [],
            })
        });
    let mut response = axum::Json(data).into_response();
    secure_headers(&mut response);
    response
}

/// Build and system identification for the update/rollback lane. Read-only.
async fn recovery_system(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if let Err(response) = recovery_caller(&state, &headers).await {
        return response;
    }
    let data = tokio::task::spawn_blocking(crate::recovery_tools::read_system)
        .await
        .unwrap_or_else(|_| serde_json::json!({ "recoveryVersion": 1 }));
    let mut response = axum::Json(data).into_response();
    secure_headers(&mut response);
    response
}

/// Quarantines (or releases) an app after repeated crashes. A quarantined app is
/// never auto-restarted; disabling also stops its runtime when possible.
async fn recovery_quarantine(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    if body.len() > 1024 {
        return error(StatusCode::PAYLOAD_TOO_LARGE);
    }
    if headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let caller = match recovery_caller(&state, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(object) = value.as_object() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if object
        .keys()
        .any(|key| !["appId", "installationId", "disabled"].contains(&key.as_str()))
    {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(app_id) = value
        .get("appId")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.is_empty() && value.len() <= 200)
        .map(str::to_owned)
    else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(disabled) = value.get("disabled").and_then(serde_json::Value::as_bool) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let target = app_id.clone();
    if !crate::recovery_settings::update(state.state_dir.as_deref(), move |settings| {
        settings.set_disabled(target, disabled)
    })
    .await
    {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    }
    if disabled
        && let Some(installation_id) = value
            .get("installationId")
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.is_empty() && value.len() <= 200)
            .map(str::to_owned)
        && let Some(apps) = state.apps.clone()
    {
        let scope = caller.scope();
        let audit_id = app_id.clone();
        let stopped = tokio::task::spawn_blocking(move || {
            apps.scoped_runtime(scope, &app_id, &installation_id, crate::RuntimeAction::Stop)
        })
        .await;
        let stopped_ok = matches!(&stopped, Ok(Ok(_)));
        let target = match &stopped {
            Ok(Err(error)) => app_failure_target(&audit_id, error),
            Err(_) => bounded_audit_target(&format!("{audit_id} · runtime-task-failed")),
            _ => audit_id.clone(),
        };
        record_audit(
            &state,
            rumahl_core::AuditActor::Os,
            rumahl_core::AuditAction::AppRuntimeStopped,
            if stopped_ok {
                rumahl_core::AuditOutcome::Success
            } else {
                rumahl_core::AuditOutcome::Failure
            },
            Some(target.as_str()),
        );
    }
    record_audit(
        &state,
        caller.audit_actor(),
        rumahl_core::AuditAction::Maintenance,
        rumahl_core::AuditOutcome::Success,
        Some(if disabled {
            "quarantine app"
        } else {
            "release app"
        }),
    );
    let mut response = StatusCode::NO_CONTENT.into_response();
    secure_headers(&mut response);
    response
}

async fn recovery_disks(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if let Err(response) = recovery_caller(&state, &headers).await {
        return response;
    }
    let mut response =
        axum::Json(serde_json::json!({ "devices": crate::sensors::read_disks() })).into_response();
    secure_headers(&mut response);
    response
}

async fn recovery_disk_test(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    if body.len() > 1024 {
        return error(StatusCode::PAYLOAD_TOO_LARGE);
    }
    if headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let caller = match recovery_caller(&state, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(name) = value
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|value| !value.is_empty() && value.len() <= 128)
    else {
        return error(StatusCode::BAD_REQUEST);
    };
    let test = value
        .get("test")
        .and_then(|v| v.as_str())
        .unwrap_or("short");
    let ok = crate::sensors::run_disk_test(name, test);
    record_audit(
        &state,
        caller.audit_actor(),
        rumahl_core::AuditAction::Maintenance,
        if ok {
            rumahl_core::AuditOutcome::Success
        } else {
            rumahl_core::AuditOutcome::Failure
        },
        Some("disk-test"),
    );
    let mut response = if ok {
        StatusCode::NO_CONTENT.into_response()
    } else {
        error(StatusCode::SERVICE_UNAVAILABLE)
    };
    secure_headers(&mut response);
    response
}

/// Reads the recovery environment settings (auto-repair, safe mode).
async fn recovery_settings_get(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = recovery_or_shell_caller(&state, &headers).await {
        return response;
    }
    let settings = crate::recovery_settings::load(state.state_dir.as_deref());
    let mut response = axum::Json(settings).into_response();
    secure_headers(&mut response);
    response
}

async fn recovery_settings_put(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    if body.len() > 1024 {
        return error(StatusCode::PAYLOAD_TOO_LARGE);
    }
    if headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let caller = match recovery_caller(&state, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct RepairPreference {
        auto_repair: bool,
        // Older clients echoed the entire settings document.
        #[serde(rename = "safeMode")]
        _safe_mode: Option<bool>,
        #[serde(rename = "disabledApps")]
        _disabled_apps: Option<Vec<String>>,
    }
    let Ok(settings) = serde_json::from_slice::<RepairPreference>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    // Quarantine and boot mode have separate operations. A stale copy from
    // the settings page must never undo a quarantine or change the boot mode.
    if !crate::recovery_settings::update(state.state_dir.as_deref(), move |current| {
        current.auto_repair = settings.auto_repair;
        Ok(())
    })
    .await
    {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    }
    record_audit(
        &state,
        caller.audit_actor(),
        rumahl_core::AuditAction::Maintenance,
        rumahl_core::AuditOutcome::Success,
        Some("recovery settings"),
    );
    let mut response = StatusCode::NO_CONTENT.into_response();
    secure_headers(&mut response);
    response
}

/// Host-wide maintenance is authorized independently by a root-owned operator
/// allowlist in the broker. A valid browser session alone grants no host rights.
async fn recovery_host_status(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
) -> Response {
    let caller = match recovery_or_shell_caller(&state, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let mut value = serde_json::json!({"action": "status"});
    if let Some(object) = value.as_object_mut() {
        caller.insert_host_auth(object);
    }
    recovery_host_call(value).await
}

async fn recovery_host_action(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let caller = match recovery_or_shell_caller(&state, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    if body.len() > 1024 {
        return error(StatusCode::PAYLOAD_TOO_LARGE);
    }
    if headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(object) = value.as_object_mut() else {
        return error(StatusCode::BAD_REQUEST);
    };
    let keys: &[&str] = match object.get("action").and_then(|value| value.as_str()) {
        Some("reboot")
            if object
                .get("safeMode")
                .is_some_and(serde_json::Value::is_boolean) =>
        {
            &["action", "safeMode"]
        }
        Some("backup") => &["action"],
        Some("restore")
            if object
                .get("backupId")
                .and_then(|value| value.as_str())
                .is_some_and(|id| {
                    id.len() == 32
                        && id
                            .bytes()
                            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
                }) =>
        {
            &["action", "backupId"]
        }
        Some("fsck")
        | Some("fsck-repair")
        | Some("restart-services")
        | Some("start-platform")
        | Some("reset")
        | Some("reinstall")
        | Some("rollback")
        | Some("poweroff") => &["action"],
        Some("restart-service")
            if object
                .get("service")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|service| {
                    matches!(
                        service,
                        "renderer" | "apps" | "docker" | "network" | "platform"
                    )
                }) =>
        {
            &["action", "service"]
        }
        Some("schedule")
            if object
                .get("enabled")
                .is_some_and(serde_json::Value::is_boolean)
                && object
                    .get("intervalHours")
                    .and_then(serde_json::Value::as_u64)
                    .is_some()
                && object
                    .get("keep")
                    .and_then(serde_json::Value::as_u64)
                    .is_some() =>
        {
            &["action", "enabled", "intervalHours", "keep"]
        }
        _ => return error(StatusCode::BAD_REQUEST),
    };
    if object.len() != keys.len() || object.keys().any(|key| !keys.contains(&key.as_str())) {
        return error(StatusCode::BAD_REQUEST);
    }
    let action = object
        .get("action")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_owned();
    // The OS core is never stopped, disabled or restarted on its own. Only a
    // full OS restart/shutdown may replace core services; app runtime and
    // network services remain individually restartable.
    if action == "restart-services"
        || (action == "restart-service"
            && matches!(
                object.get("service").and_then(|value| value.as_str()),
                Some("platform" | "renderer" | "apps")
            ))
    {
        record_audit(
            &state,
            caller.audit_actor(),
            rumahl_core::AuditAction::Maintenance,
            rumahl_core::AuditOutcome::Denied,
            Some(&format!("host request denied: {action}")),
        );
        return error(StatusCode::FORBIDDEN);
    }
    caller.insert_host_auth(object);
    let response = recovery_host_call(value).await;
    record_audit(
        &state,
        caller.audit_actor(),
        rumahl_core::AuditAction::Maintenance,
        if matches!(response.status(), StatusCode::ACCEPTED | StatusCode::OK) {
            rumahl_core::AuditOutcome::Success
        } else {
            rumahl_core::AuditOutcome::Denied
        },
        Some(&format!("host request: {action}")),
    );
    response
}

async fn recovery_host_call(value: serde_json::Value) -> Response {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let result = tokio::time::timeout(Duration::from_secs(5), async {
        let mut stream = UnixStream::connect("/run/rumahl-recovery/control.sock").await?;
        // A replaced socket must not let an unprivileged service impersonate root.
        if stream.peer_cred()?.uid() != 0 {
            return Err(std::io::Error::other("untrusted recovery peer"));
        }
        let mut request = serde_json::to_vec(&value).map_err(std::io::Error::other)?;
        request.push(b'\n');
        stream.write_all(&request).await?;
        let mut reader = BufReader::new(stream);
        let mut frame = Vec::new();
        loop {
            let available = reader.fill_buf().await?;
            if available.is_empty() {
                return Err(std::io::Error::other("incomplete recovery response"));
            }
            let length = available
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(available.len(), |index| index + 1);
            if frame.len() + length > 131_072 {
                return Err(std::io::Error::other("recovery response too large"));
            }
            let complete = available[length - 1] == b'\n';
            frame.extend_from_slice(&available[..length]);
            reader.consume(length);
            if complete {
                break;
            }
        }
        serde_json::from_slice::<serde_json::Value>(&frame).map_err(std::io::Error::other)
    })
    .await;
    let Ok(Ok(value)) = result else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let status = match value.get("status").and_then(|value| value.as_u64()) {
        Some(200) => StatusCode::OK,
        Some(202) => StatusCode::ACCEPTED,
        Some(400) => StatusCode::BAD_REQUEST,
        Some(403) => StatusCode::FORBIDDEN,
        Some(409) => StatusCode::CONFLICT,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    let mut response = (status, axum::Json(value)).into_response();
    secure_headers(&mut response);
    response
}

/// Guided restart. `target: "shell"` asks the client to reload (it always can);
/// `target: "app"` restarts one installed app's runtime through the supervisor
/// or, for a streamed app, ends its live session. Recovery-password sessions
/// use the recovery-scoped app provider without consulting accounts.sqlite.
async fn recovery_restart(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    if body.len() > 4096 {
        return error(StatusCode::PAYLOAD_TOO_LARGE);
    }
    if headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let caller = match recovery_or_shell_caller(&state, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(object) = value.as_object() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if object
        .keys()
        .any(|key| !["target", "appId", "installationId"].contains(&key.as_str()))
    {
        return error(StatusCode::BAD_REQUEST);
    }
    match value.get("target").and_then(|v| v.as_str()) {
        Some("shell") => {
            record_audit(
                &state,
                caller.audit_actor(),
                rumahl_core::AuditAction::Maintenance,
                rumahl_core::AuditOutcome::Success,
                Some("shell"),
            );
            let mut response = StatusCode::NO_CONTENT.into_response();
            secure_headers(&mut response);
            response
        }
        Some("app") => {
            if crate::recovery_settings::load(state.state_dir.as_deref()).safe_mode {
                return error(StatusCode::FORBIDDEN);
            }
            let (Some(app_id), Some(installation_id)) = (
                value
                    .get("appId")
                    .and_then(|v| v.as_str())
                    .filter(|value| !value.is_empty() && value.len() <= 200)
                    .map(str::to_owned),
                value
                    .get("installationId")
                    .and_then(|v| v.as_str())
                    .filter(|value| !value.is_empty() && value.len() <= 200)
                    .map(str::to_owned),
            ) else {
                return error(StatusCode::BAD_REQUEST);
            };
            let Some(apps) = state.apps.clone() else {
                return error(StatusCode::SERVICE_UNAVAILABLE);
            };
            let scope = caller.scope();
            let actor = caller.audit_actor();
            let audit_id = app_id.clone();
            match tokio::task::spawn_blocking(move || match scope {
                crate::AppAccessScope::Recovery => apps
                    .recovery_restart(&app_id, &installation_id)
                    .map(|runtime| runtime.as_str()),
                crate::AppAccessScope::User(identity) => {
                    match apps.runtime(
                        identity,
                        &app_id,
                        &installation_id,
                        crate::RuntimeAction::Stop,
                    ) {
                        Ok(_) => apps
                            .runtime(
                                identity,
                                &app_id,
                                &installation_id,
                                crate::RuntimeAction::Start,
                            )
                            .map(|runtime| runtime.as_str()),
                        Err(crate::AppAccessError::Unavailable) => {
                            // Streamed programs have no container runtime. Ending
                            // their app session is the restart: the open window
                            // starts a fresh session on its next launch.
                            let streamed = apps.stream_app(identity, &app_id, &installation_id)?;
                            if !streamed {
                                return Err(crate::AppAccessError::Unavailable);
                            }
                            apps.stop_stream(identity, &installation_id)?;
                            Ok("stopped")
                        }
                        Err(error) => Err(error),
                    }
                }
            })
            .await
            {
                Ok(Ok(runtime)) => {
                    record_audit(
                        &state,
                        actor,
                        if runtime == "stopped" {
                            rumahl_core::AuditAction::AppRuntimeStopped
                        } else {
                            rumahl_core::AuditAction::AppRuntimeStarted
                        },
                        rumahl_core::AuditOutcome::Success,
                        Some(audit_id.as_str()),
                    );
                    let mut response = axum::Json(serde_json::json!({
                        "recoveryVersion": 1,
                        "ok": true,
                        "state": runtime,
                    }))
                    .into_response();
                    secure_headers(&mut response);
                    response
                }
                Ok(Err(error)) => {
                    let target = app_failure_target(&audit_id, &error);
                    record_audit(
                        &state,
                        actor,
                        rumahl_core::AuditAction::AppRuntimeStarted,
                        rumahl_core::AuditOutcome::Failure,
                        Some(target.as_str()),
                    );
                    crate::app_error(error)
                }
                Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
            }
        }
        _ => error(StatusCode::BAD_REQUEST),
    }
}

async fn recovery_self_heal(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let caller = match recovery_or_shell_caller(&state, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let Some(apps) = state.apps.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let settings = crate::recovery_settings::load(state.state_dir.as_deref());
    let scope = caller.scope();
    let actor = caller.audit_actor();
    let result = tokio::task::spawn_blocking(move || {
        let catalog = apps.scoped_catalog(scope)?;
        let mut actions = Vec::new();
        for app in catalog
            .into_iter()
            .filter(|app| app.runtime == "container" && app.lifecycle == "always-on")
        {
            if crate::recovery_settings::is_disabled(&settings, &app.id) {
                actions.push(serde_json::json!({
                    "appId": app.id, "outcome": "skipped", "detail": "app disabled",
                }));
                continue;
            }
            let installation = app.installation_id.to_string();
            let status =
                apps.scoped_runtime(scope, &app.id, &installation, crate::RuntimeAction::Status);
            let (outcome, detail) = match status {
                Ok(crate::RuntimeState::Running) => ("skipped", "already running"),
                Ok(crate::RuntimeState::Stopped) if settings.safe_mode => {
                    ("skipped", "safe mode enabled")
                }
                Ok(crate::RuntimeState::Stopped) => match apps.scoped_runtime(
                    scope,
                    &app.id,
                    &installation,
                    crate::RuntimeAction::Start,
                ) {
                    Ok(crate::RuntimeState::Running) => ("success", "service started"),
                    _ => ("failure", "service could not be started"),
                },
                Err(_) => ("failure", "runtime status unavailable or denied"),
            };
            actions
                .push(serde_json::json!({ "appId": app.id, "outcome": outcome, "detail": detail }));
        }
        Ok::<_, crate::AppAccessError>(actions)
    })
    .await;
    let actions = match result {
        Ok(Ok(actions)) => actions,
        Ok(Err(err)) => return crate::app_error(err),
        Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
    };
    for action in &actions {
        if action["outcome"] == "skipped" {
            continue;
        }
        record_audit(
            &state,
            actor.clone(),
            rumahl_core::AuditAction::SelfHeal,
            if action["outcome"] == "success" {
                rumahl_core::AuditOutcome::Success
            } else {
                rumahl_core::AuditOutcome::Failure
            },
            action["appId"].as_str(),
        );
    }
    let ok = !actions.iter().any(|action| action["outcome"] == "failure");
    record_audit(
        &state,
        actor,
        rumahl_core::AuditAction::SelfHeal,
        if ok {
            rumahl_core::AuditOutcome::Success
        } else {
            rumahl_core::AuditOutcome::Failure
        },
        Some("always-on services"),
    );
    let mut response = axum::Json(serde_json::json!({
        "recoveryVersion": 1, "ok": ok, "actions": actions,
    }))
    .into_response();
    secure_headers(&mut response);
    response
}

/// Every program/service reports its activity here (app launches, crashes,
/// unresponsiveness, stops). The record lands in the central audit log.
async fn shell_process_action(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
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
    let user = match crate::preferences::user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(object) = value.as_object() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if object.keys().any(|key| key != "action" && key != "pids") {
        return error(StatusCode::BAD_REQUEST);
    }
    let action = match value.get("action").and_then(serde_json::Value::as_str) {
        Some(action @ ("terminate" | "kill" | "suspend" | "resume")) => action,
        _ => return error(StatusCode::BAD_REQUEST),
    };
    let Some(pids) = value.get("pids").and_then(serde_json::Value::as_array) else {
        return error(StatusCode::BAD_REQUEST);
    };
    if pids.is_empty() || pids.len() > 64 || pids.iter().any(|pid| !pid.is_u64()) {
        return error(StatusCode::BAD_REQUEST);
    }
    let pids: Vec<u64> = pids.iter().filter_map(serde_json::Value::as_u64).collect();
    let Some(files) = state.host_files.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let Some(admin) = state.admin.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let username = match tokio::task::spawn_blocking(move || files.username(user)).await {
        Ok(Ok(username)) => username,
        Ok(Err(failure)) => {
            return error(match failure {
                crate::HostError::Missing => StatusCode::NOT_FOUND,
                crate::HostError::Invalid => StatusCode::BAD_REQUEST,
                crate::HostError::Denied => StatusCode::FORBIDDEN,
                crate::HostError::Limit => StatusCode::PAYLOAD_TOO_LARGE,
                crate::HostError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            });
        }
        Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
    };
    let is_admin = match tokio::task::spawn_blocking(move || admin.role(user)).await {
        Ok(Ok(role)) => role.is_administrator(),
        _ => false,
    };
    let payload = serde_json::json!({
        "op": "process-signal",
        "username": username,
        "admin": is_admin,
        "signal": action,
        "pids": pids,
    });
    let result = tokio::task::spawn_blocking(move || crate::host_config::request(&payload)).await;
    let response = match result {
        Ok(Ok(value)) if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true) => {
            let mut response = axum::Json(serde_json::json!({
                "results": value.get("results").cloned().unwrap_or_else(|| serde_json::json!([])),
            }))
            .into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Ok(_)) => error(StatusCode::BAD_REQUEST),
        Ok(Err(crate::host_config::HostConfigError::Unavailable)) | Err(_) => {
            error(StatusCode::SERVICE_UNAVAILABLE)
        }
        Ok(Err(crate::host_config::HostConfigError::Protocol)) => error(StatusCode::BAD_GATEWAY),
    };
    record_audit(
        &state,
        rumahl_core::AuditActor::User(user),
        rumahl_core::AuditAction::Maintenance,
        if response.status().is_success() {
            rumahl_core::AuditOutcome::Success
        } else {
            rumahl_core::AuditOutcome::Denied
        },
        Some("process-action"),
    );
    response
}

async fn shell_health(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if let Err(response) = crate::preferences::user(&state, &headers).await {
        return response;
    }
    recovery_status_response(&state)
}

async fn shell_processes(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if let Err(response) = crate::preferences::user(&state, &headers).await {
        return response;
    }
    match tokio::task::spawn_blocking(crate::processes::read_processes).await {
        Ok(snapshot) => {
            let mut response = axum::Json(snapshot).into_response();
            secure_headers(&mut response);
            response
        }
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

/// Bounds browser-provided launch/crash diagnostics before they enter the
/// audit log. Caller-supplied text is stripped of control characters so the
/// activity view never receives terminal escapes or embedded newlines.
fn clean_audit_text(value: &str, limit: usize) -> Option<String> {
    let mut clean = String::new();
    let mut count = 0_usize;
    let mut pending_space = false;
    for character in value.chars() {
        if character.is_control() || character.is_whitespace() {
            pending_space = !clean.is_empty();
            continue;
        }
        if pending_space && count < limit {
            clean.push(' ');
            count += 1;
        }
        pending_space = false;
        if count >= limit {
            break;
        }
        clean.push(character);
        count += 1;
    }
    let trimmed = clean.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn clean_report_detail(value: &str) -> Option<String> {
    clean_audit_text(value, 200)
}

async fn shell_report(
    State(state): State<Arc<GatewayState>>,
    axum::Extension(repairs): axum::Extension<Arc<crate::repair_limiter::RepairLimiter>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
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
    let identity = match legacy_recovery_identity(&state, &headers).await {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(object) = value.as_object() else {
        return error(StatusCode::BAD_REQUEST);
    };
    if object.keys().any(|key| {
        !matches!(
            key.as_str(),
            "appId" | "event" | "action" | "installationId" | "detail"
        )
    }) {
        return error(StatusCode::BAD_REQUEST);
    }
    // Generic shell activity (navigation, mode switch, window/appearance actions).
    if let Some(action) = value.get("action").and_then(|v| v.as_str()) {
        if action.is_empty() || action.len() > 200 {
            return error(StatusCode::BAD_REQUEST);
        }
        record_audit(
            &state,
            rumahl_core::AuditActor::User(identity.user_id),
            rumahl_core::AuditAction::Activity,
            rumahl_core::AuditOutcome::Success,
            Some(action),
        );
        let mut response = StatusCode::NO_CONTENT.into_response();
        secure_headers(&mut response);
        return response;
    }
    let Some(app_id) = value
        .get("appId")
        .and_then(|v| v.as_str())
        .filter(|value| !value.is_empty() && value.len() <= 200)
        .map(str::to_owned)
    else {
        return error(StatusCode::BAD_REQUEST);
    };
    let event = value.get("event").and_then(|v| v.as_str());
    let (action, outcome) = match event {
        Some("crashed") => (
            rumahl_core::AuditAction::AppCrashed,
            rumahl_core::AuditOutcome::Failure,
        ),
        Some("unresponsive") => (
            rumahl_core::AuditAction::AppUnresponsive,
            rumahl_core::AuditOutcome::Failure,
        ),
        Some("launch-failed") => (
            rumahl_core::AuditAction::AppLaunchFailed,
            rumahl_core::AuditOutcome::Failure,
        ),
        Some("launched") => (
            rumahl_core::AuditAction::AppLaunched,
            rumahl_core::AuditOutcome::Success,
        ),
        Some("stopped") => (
            rumahl_core::AuditAction::AppRuntimeStopped,
            rumahl_core::AuditOutcome::Success,
        ),
        Some("background-error") => (
            rumahl_core::AuditAction::AppBackgroundError,
            rumahl_core::AuditOutcome::Failure,
        ),
        Some("app-activity") => (
            rumahl_core::AuditAction::Activity,
            rumahl_core::AuditOutcome::Success,
        ),
        Some("bridge-allowed") => (
            rumahl_core::AuditAction::CapabilityInvoked,
            rumahl_core::AuditOutcome::Success,
        ),
        Some("bridge-denied") => (
            rumahl_core::AuditAction::CapabilityDenied,
            rumahl_core::AuditOutcome::Denied,
        ),
        Some("bridge-failed") => (
            rumahl_core::AuditAction::CapabilityInvoked,
            rumahl_core::AuditOutcome::Failure,
        ),
        _ => return error(StatusCode::BAD_REQUEST),
    };
    let detail = if matches!(
        event,
        Some(
            "background-error"
                | "app-activity"
                | "bridge-allowed"
                | "bridge-denied"
                | "bridge-failed"
        )
    ) {
        let Some(detail) = value.get("detail").and_then(|v| v.as_str()).filter(|code| {
            code.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                && code.len() <= 64
                && code.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'.' | b'-' | b'_')
                })
        }) else {
            return error(StatusCode::BAD_REQUEST);
        };
        let Some(installation) = value
            .get("installationId")
            .and_then(|v| v.as_str())
            .map(str::to_owned)
        else {
            return error(StatusCode::BAD_REQUEST);
        };
        let Some(apps) = state.apps.clone() else {
            return error(StatusCode::SERVICE_UNAVAILABLE);
        };
        let reported_app = app_id.clone();
        match tokio::task::spawn_blocking(move || {
            apps.installed(identity, &reported_app, &installation)
        })
        .await
        {
            Ok(Ok(_)) => Some(detail.to_owned()),
            Ok(Err(cause)) => return crate::app_error(cause),
            Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else if event == Some("launch-failed") {
        value
            .get("detail")
            .and_then(|v| v.as_str())
            .and_then(clean_report_detail)
    } else {
        None
    };
    // The server-side launch audit already records the concrete API failure.
    // The browser report may arrive right after it; avoid a duplicate entry.
    if matches!(action, rumahl_core::AuditAction::AppLaunchFailed)
        && let Some(audit) = &state.audit
    {
        let query = rumahl_core::AuditQuery {
            action: Some(rumahl_core::AuditAction::AppLaunchFailed),
            outcome: Some(rumahl_core::AuditOutcome::Failure),
            since: Some(rumahl_core::UnixTimestamp::from_seconds(
                now_seconds().saturating_sub(10),
            )),
            limit: 32,
            ..Default::default()
        };
        if audit.query_system(&query).is_ok_and(|events| {
            events.iter().any(
                |event| matches!(&event.actor, rumahl_core::AuditActor::App(id) if id == &app_id),
            )
        }) {
            let mut response = StatusCode::NO_CONTENT.into_response();
            secure_headers(&mut response);
            return response;
        }
    }
    let audit_target = if matches!(action, rumahl_core::AuditAction::AppLaunchFailed) {
        match detail.as_deref() {
            Some(reason) => Some(bounded_audit_target(&format!("{app_id} · {reason}"))),
            None => Some(app_id.clone()),
        }
    } else {
        detail.or_else(|| Some(app_id.clone()))
    };
    record_audit(
        &state,
        rumahl_core::AuditActor::App(app_id.clone()),
        action,
        outcome,
        audit_target.as_deref(),
    );
    // Self-healing: only a confirmed crash report can trigger a repair. Browser
    // "unresponsive" reports are advisory: stopping a container that is merely
    // slow to paint its first UI caused restart loops for large apps.
    if matches!(action, rumahl_core::AuditAction::AppCrashed)
        && let Some(installation_id) = value
            .get("installationId")
            .and_then(|v| v.as_str())
            .filter(|value| !value.is_empty() && value.len() <= 200)
            .map(str::to_owned)
        && let Some(apps) = state.apps.clone()
        && let Ok(id) = InstallationId::parse(&installation_id)
        && let Some(mut repair) = repairs.begin(id)
    {
        let user = identity.user_id;
        let session = identity.session_id;
        let audit_id = app_id.clone();
        let directory = state.state_dir.clone();
        let recovered = tokio::task::spawn_blocking(move || {
            let allowed = || {
                let settings = crate::recovery_settings::load(directory.as_deref());
                settings.auto_repair
                    && !settings.safe_mode
                    && !crate::recovery_settings::is_disabled(&settings, &app_id)
            };
            if !allowed() {
                repair.denied();
                return Ok(None);
            }
            // Browser-reported unresponsiveness must never stop a healthy
            // runtime in a loop (for example while a large app is still
            // loading its UI). Only repair runtimes the OS itself confirms
            // are not running.
            if matches!(
                apps.runtime(
                    identity,
                    &app_id,
                    &installation_id,
                    crate::RuntimeAction::Status,
                ),
                Ok(crate::RuntimeState::Running)
            ) {
                return Ok(None);
            }
            if let Err(err) = apps.runtime(
                identity,
                &app_id,
                &installation_id,
                crate::RuntimeAction::Stop,
            ) {
                if matches!(err, crate::AppAccessError::Denied) {
                    repair.denied();
                }
                return Err(err);
            }
            // A quarantine may have been set while the runtime was stopping.
            if !allowed() {
                return Ok(None);
            }
            apps.runtime(
                ShellIdentity {
                    user_id: user,
                    session_id: session,
                },
                &app_id,
                &installation_id,
                crate::RuntimeAction::Start,
            )
            .map(Some)
        })
        .await;
        let (heal_action, heal_outcome, heal_target) = match &recovered {
            Ok(Ok(None)) => {
                let mut response = StatusCode::NO_CONTENT.into_response();
                secure_headers(&mut response);
                return response;
            }
            Ok(Ok(Some(crate::RuntimeState::Running))) => (
                rumahl_core::AuditAction::ServiceRecovered,
                rumahl_core::AuditOutcome::Success,
                audit_id.clone(),
            ),
            Ok(Err(error)) => (
                rumahl_core::AuditAction::SelfHeal,
                rumahl_core::AuditOutcome::Failure,
                app_failure_target(&audit_id, error),
            ),
            Err(_) => (
                rumahl_core::AuditAction::SelfHeal,
                rumahl_core::AuditOutcome::Failure,
                bounded_audit_target(&format!("{audit_id} · runtime-task-failed")),
            ),
            Ok(Ok(Some(_))) => (
                rumahl_core::AuditAction::SelfHeal,
                rumahl_core::AuditOutcome::Failure,
                bounded_audit_target(&format!("{audit_id} · runtime-not-running")),
            ),
        };
        record_audit(
            &state,
            rumahl_core::AuditActor::Os,
            heal_action,
            heal_outcome,
            Some(heal_target.as_str()),
        );
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    secure_headers(&mut response);
    response
}

/// The central emergency & maintenance hub. Rendered without the shell renderer
/// so it stays available when the shell is down. Shows system status and, when
/// signed in, the recent activity log.
async fn recovery(headers: HeaderMap) -> Response {
    let german = headers
        .get("accept-language")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|value| value.trim_start().to_ascii_lowercase().starts_with("de"));
    let body = include_str!("recovery.html").replace("{{lang}}", if german { "de" } else { "en" });
    let mut response = Response::new(Body::from(body));
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    response.headers_mut().insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; style-src 'self' 'unsafe-inline'; script-src 'self'; connect-src 'self'; img-src 'self' data:; font-src 'self' data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        ),
    );
    secure_headers(&mut response);
    response
}

/// Standalone recovery controller, independent of the shell renderer.
async fn recovery_script() -> Response {
    let script = include_str!("recovery.js");
    let mut response = Response::new(Body::from(script));
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/javascript; charset=utf-8"),
    );
    response.headers_mut().insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; base-uri 'none'"),
    );
    secure_headers(&mut response);
    response
}
pub(super) fn credential(headers: &HeaderMap) -> Result<Zeroizing<String>, ()> {
    if headers.get_all(COOKIE).iter().count() != 1 {
        return Err(());
    }
    let value = headers.get(COOKIE).ok_or(())?.to_str().map_err(|_| ())?;
    if value.len() > MAX_COOKIE_BYTES {
        return Err(());
    }
    let preferred = if request_scheme(headers) == "http" {
        SESSION_COOKIE_HTTP
    } else {
        SESSION_COOKIE
    };
    let mut preferred_token: Option<Zeroizing<String>> = None;
    let mut fallback_token: Option<Zeroizing<String>> = None;
    for pair in value.split(';') {
        let Some((name, token)) = pair.trim().split_once('=') else {
            return Err(());
        };
        if name == SESSION_COOKIE || name == SESSION_COOKIE_HTTP {
            if token.len() != 43
                || !token
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
            {
                return Err(());
            }
            let slot = if name == preferred {
                &mut preferred_token
            } else {
                &mut fallback_token
            };
            if slot.is_some() {
                return Err(());
            }
            *slot = Some(Zeroizing::new(token.to_owned()));
        }
    }
    preferred_token.or(fallback_token).ok_or(())
}

pub(super) fn valid_origin(headers: &HeaderMap, expected: &Url) -> bool {
    headers.get_all(ORIGIN).iter().count() == 1
        && headers.get(ORIGIN).and_then(|value| value.to_str().ok())
            == Some(expected.origin().ascii_serialization().as_str())
}

pub(super) async fn authenticate(
    state: &Arc<GatewayState>,
    credential: &str,
) -> Result<ShellIdentity, ShellBackendError> {
    let backend = Arc::clone(&state.backend);
    let credential = Zeroizing::new(credential.to_owned());
    tokio::task::spawn_blocking(move || backend.authenticate(&credential))
        .await
        .map_err(|_| ShellBackendError::Unavailable)?
}

async fn load_snapshot(
    state: &Arc<GatewayState>,
    credential: &str,
    device: Option<BrowserProfileId>,
) -> Result<ShellSnapshot, ShellBackendError> {
    let backend = Arc::clone(&state.backend);
    let credential = Zeroizing::new(credential.to_owned());
    tokio::task::spawn_blocking(move || backend.snapshot(&credential, device))
        .await
        .map_err(|_| ShellBackendError::Unavailable)?
}

fn widget_entrypoint<'a>(snapshot: &'a ShellSnapshot, id: &str) -> Option<&'a str> {
    snapshot
        .contributions()
        .iter()
        .find_map(|contribution| match contribution {
            ExtensionContribution::Widget {
                id: candidate,
                entrypoint,
                ..
            } if candidate == id => Some(entrypoint.as_str()),
            _ => None,
        })
}

fn safe_frame_url(config: &GatewayConfig, value: &str) -> Option<String> {
    if value.len() > 2048 {
        return None;
    }
    let url = Url::parse(value).ok()?;
    let origin = url.origin().ascii_serialization();
    if url.scheme() != "https"
        || config
            .allowed_origins
            .iter()
            .any(|allowed| allowed.origin().ascii_serialization() == origin)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    Some(url.origin().ascii_serialization())
}

fn frame_origins(
    state: &GatewayState,
    identity: ShellIdentity,
    snapshot: &ShellSnapshot,
) -> Vec<String> {
    let mut origins = BTreeSet::new();
    for contribution in snapshot.contributions() {
        if let ExtensionContribution::Widget { id, entrypoint, .. } = contribution
            && let Some(url) = state.widgets.resolve(identity.user_id, id, entrypoint)
            && let Some(origin) = safe_frame_url(&state.config, &url)
        {
            origins.insert(origin);
        }
    }
    let mut result: Vec<_> = origins.into_iter().take(31).collect();
    if let Some(apps) = &state.apps {
        result.extend(apps.frame_sources());
    }
    result
}

pub(super) fn secure_headers(response: &mut Response) {
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    response.headers_mut().insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    // Preserve Origin on same-origin HTML form POSTs. `no-referrer` makes
    // browsers send Origin: null, which correctly fails our CSRF check.
    response
        .headers_mut()
        .insert("referrer-policy", HeaderValue::from_static("same-origin"));
}

pub(crate) fn error(status: StatusCode) -> Response {
    if status == StatusCode::SERVICE_UNAVAILABLE {
        return unavailable_page();
    }
    let mut response = Response::new(Body::from("Request unavailable."));
    *response.status_mut() = status;
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    secure_headers(&mut response);
    response
}

/// The shell could not be served. This stays dependency-free (no renderer, no
/// assets) and points to the recovery hub, which runs in the same process.
fn unavailable_page() -> Response {
    // Calm diagnostic screen (shared with the offline kit): black, the white
    // rumahl "r" top right, a spinner first and tips/next steps only after it
    // keeps failing. Self-contained, so it renders with nothing else available.
    let body = include_str!("offline/index.html");
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    response.headers_mut().insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; font-src 'self' data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        ),
    );
    secure_headers(&mut response);
    response
}

fn backend_error(cause: ShellBackendError) -> Response {
    error(match cause {
        ShellBackendError::Unauthorized => StatusCode::UNAUTHORIZED,
        ShellBackendError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;
    use rumahl_core::{InstallationId, SessionId};
    use rumahl_ui_contracts::{
        ResolvedTheme, ShellSystemStatus, ShellTheme, ShellUser, SystemProtectionStatus,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tower::ServiceExt;

    const TOKEN: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

    struct TestBackend {
        identity: ShellIdentity,
        available: bool,
    }

    impl ShellBackend for TestBackend {
        fn authenticate(&self, token: &str) -> Result<ShellIdentity, ShellBackendError> {
            if token == TOKEN {
                Ok(self.identity)
            } else {
                Err(ShellBackendError::Unauthorized)
            }
        }

        fn snapshot(
            &self,
            token: &str,
            _device: Option<BrowserProfileId>,
        ) -> Result<ShellSnapshot, ShellBackendError> {
            if !self.available || token != TOKEN {
                return Err(ShellBackendError::Unavailable);
            }
            Ok(ShellSnapshot::new(
                "shell-build-001", "revision-001",
                ShellUser::new("Example User", "en-US").unwrap(),
                ShellTheme::from_theme(
                    "/shell/themes/sha256-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.css",
                    &ResolvedTheme::stock(),
                ).unwrap(),
                Vec::new(),
                None,
                ShellSystemStatus::new(SystemProtectionStatus::Active, 1, 1, None).unwrap(),
                vec![ExtensionContribution::widget("com.rumahl.weather.widget", "Weather", "main").unwrap()],
            ).unwrap())
        }
    }

    struct TestWidgets(&'static str);

    impl WidgetFrameResolver for TestWidgets {
        fn resolve(&self, _: UserId, _: &str, _: &str) -> Option<String> {
            Some(self.0.to_owned())
        }
    }

    type RuntimeLog = Arc<std::sync::Mutex<Vec<&'static str>>>;
    struct TestApps(InstallationId, RuntimeLog);

    impl crate::AppProvider for TestApps {
        fn start_runtime(
            &self,
            _: ShellIdentity,
            _: InstallationId,
        ) -> Result<crate::RuntimeState, crate::AppAccessError> {
            self.1.lock().unwrap().push("start");
            Ok(crate::RuntimeState::Running)
        }

        fn stop_runtime(
            &self,
            _: ShellIdentity,
            _: InstallationId,
        ) -> Result<crate::RuntimeState, crate::AppAccessError> {
            self.1.lock().unwrap().push("stop");
            Ok(crate::RuntimeState::Stopped)
        }

        fn catalog(
            &self,
            _: ShellIdentity,
        ) -> Result<Vec<crate::CatalogApp>, crate::AppAccessError> {
            Ok(vec![crate::CatalogApp {
                id: "com.rumahl.weather".into(),
                installation_id: self.0,
                title: "Weather".into(),
                version: "1.0.0".into(),
                launchable: true,
                background: false,
                capabilities: vec![],
                system_capabilities: vec![],
                runtime: "web".into(),
                lifecycle: "on-demand".into(),
                connectors: vec![],
                system: None,
            }])
        }
        fn recovery_catalog(&self) -> Result<Vec<crate::CatalogApp>, crate::AppAccessError> {
            Ok(vec![crate::CatalogApp {
                id: "com.rumahl.weather".into(),
                installation_id: self.0,
                title: "Weather".into(),
                version: "1.0.0".into(),
                launchable: true,
                background: false,
                capabilities: vec![],
                system_capabilities: vec![],
                runtime: "web".into(),
                lifecycle: "on-demand".into(),
                connectors: vec![],
                system: None,
            }])
        }
        fn recovery_runtime_status(
            &self,
            _: InstallationId,
        ) -> Result<crate::RuntimeState, crate::AppAccessError> {
            Ok(crate::RuntimeState::Running)
        }
        fn recovery_start_runtime(
            &self,
            _: InstallationId,
        ) -> Result<crate::RuntimeState, crate::AppAccessError> {
            self.1.lock().unwrap().push("recovery-start");
            Ok(crate::RuntimeState::Running)
        }
        fn recovery_stop_runtime(
            &self,
            _: InstallationId,
        ) -> Result<crate::RuntimeState, crate::AppAccessError> {
            self.1.lock().unwrap().push("recovery-stop");
            Ok(crate::RuntimeState::Stopped)
        }
        fn entrypoint(
            &self,
            _: ShellIdentity,
            _: InstallationId,
        ) -> Result<String, crate::AppAccessError> {
            Ok("web/index.html".into())
        }
        fn surface_entrypoint(
            &self,
            _: ShellIdentity,
            _: InstallationId,
            surface: &str,
        ) -> Result<String, crate::AppAccessError> {
            if surface == "com.rumahl.weather.overlay" {
                Ok("web/surface.html".into())
            } else {
                Err(crate::AppAccessError::Denied)
            }
        }
        fn asset(
            &self,
            _: ShellIdentity,
            _: InstallationId,
            _: &str,
        ) -> Result<crate::AppAsset, crate::AppAccessError> {
            Ok(crate::AppAsset {
                bytes: b"<html>surface</html>".to_vec(),
                content_type: "text/html; charset=utf-8",
            })
        }
        fn settings(
            &self,
            _: ShellIdentity,
            _: InstallationId,
        ) -> Result<Vec<crate::AppSettingInfo>, crate::AppAccessError> {
            Ok(vec![])
        }
        fn data(
            &self,
            _: ShellIdentity,
            _: InstallationId,
            _: &str,
        ) -> Result<crate::AppData, crate::AppAccessError> {
            Ok(crate::AppData::Directory(vec![]))
        }
    }

    fn surface_state(safe_mode: bool) -> (GatewayState, InstallationId, tempfile::TempDir) {
        runtime_state(safe_mode, RuntimeLog::default())
    }

    fn runtime_state(
        safe_mode: bool,
        log: RuntimeLog,
    ) -> (GatewayState, InstallationId, tempfile::TempDir) {
        let installation = InstallationId::new();
        let access = crate::AppAccess::new(
            Arc::new(TestApps(installation, log)),
            &Url::parse("https://rumahl.dev").unwrap(),
            &[Url::parse("https://rumahl.dev").unwrap()],
            &["apps.rumahl.dev".to_owned()],
            None,
        )
        .unwrap();
        let directory = tempfile::tempdir().unwrap();
        if safe_mode {
            std::fs::write(
                directory.path().join("recovery-settings.json"),
                br#"{"safeMode":true}"#,
            )
            .unwrap();
        }
        let mut state = state(true, "https://weather.apps.rumahl.dev/widget");
        state.apps = Some(Arc::new(access));
        state.state_dir = Some(directory.path().to_path_buf());
        (state, installation, directory)
    }

    fn surface_request(surface: &str, body: &str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(format!("/api/v1/shell/surfaces/{surface}/frame"))
            .header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}"))
            .header(ORIGIN, "https://rumahl.dev")
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap()
    }

    fn state(available: bool, widget_url: &'static str) -> GatewayState {
        GatewayState {
            recovery_auth: None,
            host_files: None,
            weather_warnings: None,
            config: GatewayConfig::new("https://rumahl.dev", "/private/run/rumahl-ssr.sock")
                .unwrap(),
            backend: Arc::new(TestBackend {
                identity: ShellIdentity {
                    user_id: UserId::new(),
                    session_id: SessionId::new(),
                },
                available,
            }),
            events: Arc::new(crate::InMemoryShellEvents::new(4)),
            app_operations: Arc::new(crate::AppOperationManager::new(Arc::new(
                crate::InMemoryShellEvents::new(4),
            ))),
            widgets: Arc::new(TestWidgets(widget_url)),
            streams: None,
            apps: None,
            preferences: None,
            os_mode: None,

            policies: None,
            workspace: None,
            files: None,
            oidc: None,
            browser_sessions: None,
            admin: None,
            login_slots: Arc::new(tokio::sync::Semaphore::new(2)),
            audit: None,
            state_dir: None,
            platform_config: None,
            device_setup: None,
        }
    }

    fn request(path: &str) -> Request<Body> {
        Request::builder()
            .uri(path)
            .header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}"))
            .body(Body::empty())
            .unwrap()
    }

    type SavedProfile = (String, String, Option<Vec<u8>>);

    struct TestSessions(std::sync::Mutex<Option<SavedProfile>>);

    impl crate::BrowserSessions for TestSessions {
        fn profile(&self, _user: UserId) -> Result<crate::BrowserProfile, ShellBackendError> {
            Ok(crate::BrowserProfile {
                display_name: "Example User".to_owned(),
                locale: Some("en-US".to_owned()),
                avatar_png: None,
            })
        }

        fn save_profile(
            &self,
            _user: UserId,
            name: &str,
            locale: &str,
            avatar: Option<&[u8]>,
        ) -> Result<(), ShellBackendError> {
            *self.0.lock().unwrap() = Some((
                name.to_owned(),
                locale.to_owned(),
                avatar.map(<[u8]>::to_vec),
            ));
            Ok(())
        }

        fn login(
            &self,
            _username: &str,
            _password: String,
        ) -> Result<Zeroizing<String>, ShellBackendError> {
            Err(ShellBackendError::Unavailable)
        }

        fn reauthenticate(
            &self,
            _user_id: UserId,
            _password: String,
        ) -> Result<(), ShellBackendError> {
            Err(ShellBackendError::Unavailable)
        }

        fn logout(&self, _credential: &str) -> Result<(), ShellBackendError> {
            Err(ShellBackendError::Unavailable)
        }
    }

    fn profile_state(sessions: Option<Arc<TestSessions>>) -> (GatewayState, UserId) {
        let owner = UserId::new();
        let mut gateway = state(true, "https://weather.apps.rumahl.dev/widget");
        gateway.backend = Arc::new(TestBackend {
            identity: ShellIdentity {
                user_id: owner,
                session_id: SessionId::new(),
            },
            available: true,
        });
        gateway.browser_sessions =
            sessions.map(|sessions| sessions as Arc<dyn crate::BrowserSessions>);
        (gateway, owner)
    }

    fn profile_request(method: &str, body: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri("/api/v1/shell/profile")
            .header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}"))
            .header(ORIGIN, "https://rumahl.dev")
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap()
    }

    #[tokio::test]
    async fn surface_frame_requires_origin_cookie_and_a_declared_surface() {
        let (state, installation, _directory) = surface_state(false);
        let app = router(state);
        let body = format!(r#"{{"installationId":"{installation}"}}"#);

        let accepted = app
            .clone()
            .oneshot(surface_request("com.rumahl.weather.overlay", &body))
            .await
            .unwrap();
        assert_eq!(accepted.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(accepted.into_body(), 4096)
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["surfaceId"], "com.rumahl.weather.overlay");
        assert_eq!(value["frameVersion"], 1);
        assert!(
            value["frameUrl"]
                .as_str()
                .unwrap()
                .starts_with(&format!("https://{installation}.apps.rumahl.dev/launch/"))
        );

        let unknown = app
            .clone()
            .oneshot(surface_request("com.rumahl.weather.missing", &body))
            .await
            .unwrap();
        assert_eq!(unknown.status(), StatusCode::NOT_FOUND);

        let no_origin = Request::builder()
            .method("POST")
            .uri("/api/v1/shell/surfaces/com.rumahl.weather.overlay/frame")
            .header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}"))
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(body.clone()))
            .unwrap();
        assert_eq!(
            app.clone().oneshot(no_origin).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );

        let no_cookie = Request::builder()
            .method("POST")
            .uri("/api/v1/shell/surfaces/com.rumahl.weather.overlay/frame")
            .header(ORIGIN, "https://rumahl.dev")
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap();
        assert_eq!(
            app.oneshot(no_cookie).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn disabled_apps_cannot_resolve_surface_frames() {
        let (state, installation, directory) = surface_state(false);
        std::fs::write(
            directory.path().join("recovery-settings.json"),
            br#"{"disabledApps":["com.rumahl.weather"]}"#,
        )
        .unwrap();
        let body = format!(r#"{{"installationId":"{installation}"}}"#);
        let response = router(state)
            .oneshot(surface_request("com.rumahl.weather.overlay", &body))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn safe_mode_blocks_surface_frames_before_resolution() {
        let (state, installation, _directory) = surface_state(true);
        let body = format!(r#"{{"installationId":"{installation}"}}"#);
        let response = router(state)
            .oneshot(surface_request("com.rumahl.weather.overlay", &body))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::LOCKED);
        let bytes = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["surfaceError"], "safe-mode");
    }

    #[tokio::test]
    async fn snapshot_requires_real_cookie_and_ignores_identity_headers() {
        let app = router(state(true, "https://weather.apps.rumahl.dev/widget"));
        let accepted = app
            .clone()
            .oneshot(request("/api/v1/shell/snapshot"))
            .await
            .unwrap();
        assert_eq!(accepted.status(), StatusCode::OK);
        assert_eq!(accepted.headers()[CACHE_CONTROL], "private, no-store");

        let spoofed = Request::builder()
            .uri("/api/v1/shell/snapshot")
            .header("x-rumahl-user-id", UserId::new().to_string())
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(spoofed).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );

        let duplicate = Request::builder()
            .uri("/api/v1/shell/snapshot")
            .header(
                COOKIE,
                format!("{SESSION_COOKIE}={TOKEN}; {SESSION_COOKIE}={TOKEN}"),
            )
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.oneshot(duplicate).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
    }

    async fn read_http(stream: &mut UnixStream) -> String {
        let mut request = Vec::new();
        let mut buffer = [0_u8; 2048];
        loop {
            let read = stream.read(&mut buffer).await.unwrap();
            assert!(read > 0);
            request.extend_from_slice(&buffer[..read]);
            if let Some(end) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&request[..end]);
                let length: usize = head
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length: ")
                            .and_then(|value| value.parse().ok())
                    })
                    .unwrap_or(0);
                if request.len() >= end + 4 + length {
                    return String::from_utf8(request).unwrap();
                }
            }
        }
    }

    #[test]
    fn the_gateway_adds_the_engine_token_to_a_webrtc_hello_only_once() {
        let injected = with_signaling_token(
            r#"HELLO client {"client_type":"controller","display_id":"primary"}"#,
            "engine-token",
        )
        .unwrap();
        let body: serde_json::Value =
            serde_json::from_str(injected.strip_prefix("HELLO client ").unwrap()).unwrap();
        assert_eq!(body["client_token"], "engine-token");
        assert_eq!(body["client_type"], "controller");

        let presented = r#"HELLO client {"client_token":"already-there"}"#;
        assert_eq!(with_signaling_token(presented, "engine-token"), None);
        assert_eq!(
            with_signaling_token("HELLO server {}", "engine-token"),
            None
        );
        assert_eq!(with_signaling_token("not a hello", "engine-token"), None);
    }

    #[test]
    fn stream_root_query_allows_only_shell_flags() {
        assert!(allowed_stream_root_query("socket_worker=false"));
        assert!(allowed_stream_root_query(
            "socket_worker=false&useCssScaling=true"
        ));
        assert!(allowed_stream_root_query("useCssScaling=true"));
        for query in [
            "",
            "socket_worker=true",
            "useCssScaling=false",
            "socket_worker=false&socket_worker=false",
            "socket_worker=false&command=true",
        ] {
            assert!(!allowed_stream_root_query(query), "{query}");
        }
    }

    #[tokio::test]
    async fn stream_grants_and_proxy_keep_engine_credentials_server_side() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("engine.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let id = "4485f47e-a1cd-4b7b-a7c2-203086be13f5";
        let identity = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let endpoint = StreamEndpoint::new(id, "Firefox", identity, &socket).unwrap();
        let engine_token = endpoint.token().to_owned();
        let engine = tokio::spawn(async move {
            let (mut provisioning, _) = listener.accept().await.unwrap();
            let request = read_http(&mut provisioning).await;
            assert!(request.starts_with(&format!(
                "POST /api/v1/shell/streams/{id}/api/tokens HTTP/1.1"
            )));
            assert!(request.contains("authorization: Bearer "));
            assert!(request.contains(&engine_token));
            provisioning
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nOK")
                .await
                .unwrap();
            let (mut asset, _) = listener.accept().await.unwrap();
            let request = read_http(&mut asset).await;
            assert!(request.starts_with(&format!(
                "GET /api/v1/shell/streams/{id}/?socket_worker=false&useCssScaling=true HTTP/1.1"
            )));
            assert!(request.contains(&format!("authorization: Bearer {engine_token}")));
            assert!(!request.to_ascii_lowercase().contains("cookie:"));
            let body = "<html>stream core</html>";
            asset.write_all(format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            ).as_bytes()).await.unwrap();
            let (mut status, _) = listener.accept().await.unwrap();
            let request = read_http(&mut status).await;
            assert!(request.starts_with(&format!(
                "GET /api/v1/shell/streams/{id}/api/status HTTP/1.1"
            )));
            assert!(request.contains(&format!("authorization: Bearer {engine_token}")));
            assert!(!request.to_ascii_lowercase().contains("cookie:"));
            let body = r#"{"current_mode":"websockets","available_modes":["websockets","webrtc"],"concurrent":true}"#;
            status.write_all(format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            ).as_bytes()).await.unwrap();
        });
        let provider = Arc::new(crate::RegisteredStreamProvider::new());
        provider
            .register_selkies(endpoint, &"M".repeat(48))
            .await
            .unwrap();
        let app = router(GatewayState {
            recovery_auth: None,
            host_files: None,
            weather_warnings: None,
            config: GatewayConfig::new("https://rumahl.dev", "/private/run/rumahl-ssr.sock")
                .unwrap(),
            backend: Arc::new(TestBackend {
                identity,
                available: true,
            }),
            events: Arc::new(crate::InMemoryShellEvents::new(4)),
            app_operations: Arc::new(crate::AppOperationManager::new(Arc::new(
                crate::InMemoryShellEvents::new(4),
            ))),
            widgets: Arc::new(TestWidgets("https://weather.apps.rumahl.dev/widget")),
            streams: Some(Arc::new(StreamAccess::new(provider))),
            apps: None,
            preferences: None,
            os_mode: None,

            policies: None,
            workspace: None,
            files: None,
            oidc: None,
            browser_sessions: None,
            admin: None,
            login_slots: Arc::new(tokio::sync::Semaphore::new(2)),
            audit: None,
            state_dir: None,
            platform_config: None,
            device_setup: None,
        });
        let list = app
            .clone()
            .oneshot(request("/api/v1/shell/streams"))
            .await
            .unwrap();
        assert_eq!(list.status(), StatusCode::OK);
        let body = list.into_body().collect().await.unwrap().to_bytes();
        assert!(std::str::from_utf8(&body).unwrap().contains("Firefox"));
        let rejected = Request::builder()
            .method("POST")
            .uri(format!("/api/v1/shell/streams/{id}/grant"))
            .header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(rejected).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
        let grant = Request::builder()
            .method("POST")
            .uri(format!("/api/v1/shell/streams/{id}/grant"))
            .header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}"))
            .header(ORIGIN, "https://rumahl.dev")
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(grant).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let cookie = response.headers()[SET_COOKIE].to_str().unwrap().to_owned();
        assert!(cookie.contains("HttpOnly; Secure; SameSite=Strict"));
        assert!(!cookie.contains(&"M".repeat(48)));
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(
            String::from_utf8(body.to_vec()).unwrap(),
            format!("{{\"frameUrl\":\"/api/v1/shell/streams/{id}/\"}}")
        );
        let ticket = cookie.split(';').next().unwrap();
        let unknown_query = Request::builder()
            .uri(format!(
                "/api/v1/shell/streams/{id}/?socket_worker=false&command=true"
            ))
            .header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}; {ticket}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(unknown_query).await.unwrap().status(),
            StatusCode::NOT_FOUND
        );
        let frame = Request::builder()
            .uri(format!(
                "/api/v1/shell/streams/{id}/?socket_worker=false&useCssScaling=true"
            ))
            .header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}; {ticket}"))
            .body(Body::empty())
            .unwrap();
        let frame = app.clone().oneshot(frame).await.unwrap();
        assert_eq!(frame.status(), StatusCode::OK);
        assert_eq!(frame.headers()[CONTENT_SECURITY_POLICY], STREAM_FRAME_CSP);
        let body = frame.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&body[..], b"<html>stream core</html>");
        let status = Request::builder()
            .uri(format!("/api/v1/shell/streams/{id}/api/status"))
            .header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}; {ticket}"))
            .body(Body::empty())
            .unwrap();
        let status = app.clone().oneshot(status).await.unwrap();
        assert_eq!(status.status(), StatusCode::OK);
        let body = status.into_body().collect().await.unwrap().to_bytes();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["concurrent"], true);
        let still_alive = app
            .oneshot(request("/api/v1/shell/snapshot"))
            .await
            .unwrap();
        assert_eq!(still_alive.status(), StatusCode::OK);
        engine.await.unwrap();
    }

    #[tokio::test]
    #[allow(clippy::result_large_err)]
    async fn signaling_proxy_targets_the_engine_signaling_path_with_the_server_token() {
        let directory = tempfile::tempdir().unwrap();
        let engine_socket = directory.path().join("engine.sock");
        let engine_listener = UnixListener::bind(&engine_socket).unwrap();
        let id = "5b7d97e2-3a41-4a9b-8f3e-4f5b0a8c1d22";
        let identity = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let endpoint = StreamEndpoint::new(id, "Browser", identity, &engine_socket).unwrap();
        let engine_token = endpoint.token().to_owned();
        let engine = tokio::spawn(async move {
            let (socket, _) = engine_listener.accept().await.unwrap();
            let mut upstream = tokio_tungstenite::accept_hdr_async(
                socket,
                move |request: &tungstenite::handshake::server::Request,
                      response: tungstenite::handshake::server::Response| {
                    assert_eq!(
                        request.uri().path(),
                        format!("/api/v1/shell/streams/{id}/api/webrtc/signaling/")
                    );
                    assert_eq!(
                        request.uri().query(),
                        Some(format!("token={engine_token}").as_str())
                    );
                    assert_eq!(request.headers()[ORIGIN], "http://localhost");
                    Ok(response)
                },
            )
            .await
            .unwrap();
            upstream
                .send(tungstenite::Message::Close(None))
                .await
                .unwrap();
        });
        let socket = connect_stream_socket(&endpoint, "api/webrtc/signaling/")
            .await
            .unwrap();
        drop(socket);
        engine.await.unwrap();
    }

    #[tokio::test]
    #[expect(
        clippy::result_large_err,
        reason = "tokio-tungstenite handshake callback uses a large response error"
    )]
    async fn websocket_relay_uses_server_only_token_over_unix_sockets() {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;

        let directory = tempfile::tempdir().unwrap();
        let engine_socket = directory.path().join("engine.sock");
        let engine_listener = UnixListener::bind(&engine_socket).unwrap();
        let id = "4d5a0ec1-6846-44c9-a9c9-b61315119cdf";
        let identity = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let endpoint = StreamEndpoint::new(id, "Browser", identity, &engine_socket).unwrap();
        let engine_token = endpoint.token().to_owned();
        let engine = tokio::spawn(async move {
            let (mut provisioning, _) = engine_listener.accept().await.unwrap();
            let _ = read_http(&mut provisioning).await;
            provisioning
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nOK")
                .await
                .unwrap();
            let (socket, _) = engine_listener.accept().await.unwrap();
            let mut upstream = tokio_tungstenite::accept_hdr_async(
                socket,
                move |request: &tungstenite::handshake::server::Request,
                      response: tungstenite::handshake::server::Response| {
                    assert_eq!(
                        request.uri().path(),
                        format!("/api/v1/shell/streams/{id}/api/websockets")
                    );
                    assert_eq!(
                        request.uri().query(),
                        Some(format!("token={engine_token}").as_str())
                    );
                    assert_eq!(request.headers()[ORIGIN], "http://localhost");
                    Ok(response)
                },
            )
            .await
            .unwrap();
            upstream
                .send(tungstenite::Message::Text("ready".into()))
                .await
                .unwrap();
            let message = upstream.next().await.unwrap().unwrap();
            assert_eq!(message.into_text().unwrap(), "hello");
            upstream
                .send(tungstenite::Message::Text("echo".into()))
                .await
                .unwrap();
        });
        let provider = Arc::new(crate::RegisteredStreamProvider::new());
        provider
            .register_selkies(endpoint, &"M".repeat(48))
            .await
            .unwrap();
        let app = router(GatewayState {
            recovery_auth: None,
            host_files: None,
            weather_warnings: None,
            config: GatewayConfig::new("https://rumahl.dev", "/private/run/rumahl-ssr.sock")
                .unwrap(),
            backend: Arc::new(TestBackend {
                identity,
                available: true,
            }),
            events: Arc::new(crate::InMemoryShellEvents::new(4)),
            app_operations: Arc::new(crate::AppOperationManager::new(Arc::new(
                crate::InMemoryShellEvents::new(4),
            ))),
            widgets: Arc::new(TestWidgets("https://weather.apps.rumahl.dev/widget")),
            streams: Some(Arc::new(StreamAccess::new(provider))),
            apps: None,
            preferences: None,
            os_mode: None,

            policies: None,
            workspace: None,
            files: None,
            oidc: None,
            browser_sessions: None,
            admin: None,
            login_slots: Arc::new(tokio::sync::Semaphore::new(2)),
            audit: None,
            state_dir: None,
            platform_config: None,
            device_setup: None,
        });
        let grant = Request::builder()
            .method("POST")
            .uri(format!("/api/v1/shell/streams/{id}/grant"))
            .header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}"))
            .header(ORIGIN, "https://rumahl.dev")
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(grant).await.unwrap();
        let ticket = response.headers()[SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let gateway_socket = directory.path().join("gateway.sock");
        let listener = UnixListener::bind(&gateway_socket).unwrap();
        let gateway = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let browser_stream = UnixStream::connect(&gateway_socket).await.unwrap();
        let mut request = format!("ws://localhost/api/v1/shell/streams/{id}/api/websockets")
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert(ORIGIN, HeaderValue::from_static("https://rumahl.dev"));
        request.headers_mut().insert(
            COOKIE,
            HeaderValue::from_str(&format!("{SESSION_COOKIE}={TOKEN}; {ticket}")).unwrap(),
        );
        assert!(request.uri().query().is_none());
        let (mut browser, _) = tokio_tungstenite::client_async(request, browser_stream)
            .await
            .unwrap();
        assert_eq!(
            browser.next().await.unwrap().unwrap().into_text().unwrap(),
            "ready"
        );
        browser
            .send(tungstenite::Message::Text("hello".into()))
            .await
            .unwrap();
        assert_eq!(
            browser.next().await.unwrap().unwrap().into_text().unwrap(),
            "echo"
        );
        gateway.abort();
        engine.await.unwrap();
    }

    #[tokio::test]
    async fn recovery_stays_available_when_snapshot_and_renderer_are_unavailable() {
        let app = router(state(false, "https://weather.apps.rumahl.dev/widget"));
        assert_eq!(
            app.clone().oneshot(request("/")).await.unwrap().status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/recovery")
                    .header("accept-language", "de-DE,de;q=0.9")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap();
        assert!(std::str::from_utf8(&body).unwrap().contains("lang=\"de\""));
    }

    #[tokio::test]
    async fn host_maintenance_rejects_missing_auth_origin_and_unknown_commands() {
        let app = router(state(true, "https://weather.apps.rumahl.dev/widget"));
        for (cookie, origin, body, expected) in [
            (
                false,
                "https://rumahl.dev",
                r#"{"action":"backup"}"#,
                StatusCode::UNAUTHORIZED,
            ),
            (
                true,
                "https://evil.example",
                r#"{"action":"backup"}"#,
                StatusCode::FORBIDDEN,
            ),
            (
                true,
                "https://rumahl.dev",
                r#"{"action":"execute","command":"reboot"}"#,
                StatusCode::BAD_REQUEST,
            ),
            (
                true,
                "https://rumahl.dev",
                r#"{"action":"backup","userId":"other"}"#,
                StatusCode::BAD_REQUEST,
            ),
            (
                true,
                "https://rumahl.dev",
                r#"{"action":"restore","backupId":"../state"}"#,
                StatusCode::BAD_REQUEST,
            ),
            (
                true,
                "https://rumahl.dev",
                r#"{"action":"reboot","safeMode":"yes"}"#,
                StatusCode::BAD_REQUEST,
            ),
        ] {
            let mut request = Request::builder()
                .method("POST")
                .uri("/api/v1/recovery/host")
                .header(ORIGIN, origin)
                .header(CONTENT_TYPE, "application/json");
            if cookie {
                request = request.header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}"));
            }
            let response = app
                .clone()
                .oneshot(request.body(Body::from(body)).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), expected);
        }
    }

    #[tokio::test]
    async fn recovery_mutations_require_session_origin_and_real_runtime() {
        let app = router(state(true, "https://weather.apps.rumahl.dev/widget"));
        for (authenticated, origin, expected) in [
            (false, "https://rumahl.dev", StatusCode::UNAUTHORIZED),
            (true, "https://attacker.example", StatusCode::FORBIDDEN),
            (true, "https://rumahl.dev", StatusCode::SERVICE_UNAVAILABLE),
        ] {
            let mut request = Request::builder()
                .method("POST")
                .uri("/api/v1/recovery/self-heal")
                .header(ORIGIN, origin);
            if authenticated {
                request = request.header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}"));
            }
            let response = app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), expected);
        }
    }

    struct RecordingAudit(std::sync::Mutex<Vec<rumahl_core::NewAuditEvent>>);

    impl rumahl_core::AuditLog for RecordingAudit {
        fn record(
            &self,
            event: rumahl_core::NewAuditEvent,
        ) -> Result<u64, rumahl_core::AuditError> {
            let mut events = self.0.lock().unwrap();
            events.push(event);
            Ok(events.len() as u64)
        }

        fn recent(
            &self,
            _: UserId,
            _: usize,
        ) -> Result<Vec<rumahl_core::AuditEvent>, rumahl_core::AuditError> {
            Ok(Vec::new())
        }

        fn recent_system(
            &self,
            _: usize,
        ) -> Result<Vec<rumahl_core::AuditEvent>, rumahl_core::AuditError> {
            Ok(Vec::new())
        }

        fn recent_target(
            &self,
            _: &str,
            _: usize,
        ) -> Result<Vec<rumahl_core::AuditEvent>, rumahl_core::AuditError> {
            Ok(Vec::new())
        }

        fn query_system(
            &self,
            _: &rumahl_core::AuditQuery,
        ) -> Result<Vec<rumahl_core::AuditEvent>, rumahl_core::AuditError> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn app_failure_targets_keep_the_real_reason_and_stay_bounded() {
        let action = crate::AppAccessError::Action {
            code: "image-pull-failed".to_owned(),
            detail: Some(
                "failed to register layer: lsetxattr security.capability: operation not supported"
                    .to_owned(),
            ),
            retryable: false,
        };
        assert_eq!(
            app_failure_target("com.adguard.home.server", &action),
            "com.adguard.home.server · image-pull-failed: failed to register layer: lsetxattr security.capability: operation not supported"
        );
        assert_eq!(
            app_failure_target("app", &crate::AppAccessError::Denied),
            "app · permission-denied"
        );
        let long = crate::AppAccessError::Action {
            code: "runtime-failed".to_owned(),
            detail: Some("ä".repeat(300)),
            retryable: true,
        };
        let target = app_failure_target("com.example.app", &long);
        assert!(target.len() <= rumahl_core::MAX_TARGET_BYTES);
        assert!(target.starts_with("com.example.app · runtime-failed: "));
    }

    #[tokio::test]
    async fn failed_launch_requests_are_logged_even_though_successful_renewals_are_skipped() {
        assert_eq!(
            api_error_summary(br#"{"error":"action-failed","code":"runtime-supervisor-unavailable","detail":"not running"}"#).as_deref(),
            Some("runtime-supervisor-unavailable: not running")
        );
        assert_eq!(
            api_error_summary(b"<!doctype html><title>Offline</title>"),
            None
        );
        let audit = Arc::new(RecordingAudit(std::sync::Mutex::new(Vec::new())));
        let mut gateway = state(true, "https://weather.apps.rumahl.dev/widget");
        gateway.audit = Some(audit.clone());
        let app = router(gateway);
        let request = Request::builder()
            .method("POST")
            .uri("/api/v1/shell/apps/app.immich.server/launch")
            .header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}"))
            .header(ORIGIN, "https://rumahl.dev")
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(
                r#"{"installationId":"01990000-0000-7000-8000-000000000001"}"#,
            ))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let events = audit.0.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action, rumahl_core::AuditAction::AppLaunchFailed);
        assert_eq!(events[0].outcome, rumahl_core::AuditOutcome::Failure);
        assert_eq!(
            events[0].actor,
            rumahl_core::AuditActor::App("app.immich.server".to_owned())
        );
        assert!(
            events[0]
                .target
                .as_deref()
                .is_some_and(|target| target.starts_with("app.immich.server · HTTP 503"))
        );
    }

    #[tokio::test]
    async fn repeated_crash_reports_restart_once_and_respect_recovery_settings() {
        let log = RuntimeLog::default();
        let (gateway, installation, directory) = runtime_state(false, log.clone());
        let app = router(gateway);
        let report = |event: &str| {
            Request::builder().method("POST").uri("/api/v1/shell/report")
                .header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}"))
                .header(ORIGIN, "https://rumahl.dev")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::json!({
                    "appId": "com.rumahl.weather", "installationId": installation.to_string(), "event": event
                }).to_string())).unwrap()
        };
        let path = directory.path().join("recovery-settings.json");
        for data in [
            r#"{"safeMode":true}"#,
            r#"{"autoRepair":false}"#,
            r#"{"disabledApps":["com.rumahl.weather"]}"#,
            "{",
        ] {
            std::fs::write(&path, data).unwrap();
            let response = app.clone().oneshot(report("crashed")).await.unwrap();
            assert_eq!(response.status(), StatusCode::NO_CONTENT);
            assert!(log.lock().unwrap().is_empty());
        }
        std::fs::write(&path, "{}").unwrap();
        for event in ["crashed", "unresponsive", "crashed"] {
            let response = app.clone().oneshot(report(event)).await.unwrap();
            assert_eq!(response.status(), StatusCode::NO_CONTENT);
        }
        assert_eq!(*log.lock().unwrap(), ["stop", "start"]);
    }

    #[tokio::test]
    async fn editing_auto_repair_preserves_boot_mode_and_quarantine() {
        let (gateway, _, directory) = surface_state(true);
        let state = Some(directory.path());
        assert!(
            crate::recovery_settings::update(state, |s| s.set_disabled("notes".into(), true)).await
        );
        let app = router(gateway);
        for (body, expected) in [
            (r#"{"safeMode":false}"#, StatusCode::BAD_REQUEST),
            (
                r#"{"safeMode":false,"autoRepair":false,"disabledApps":[]}"#,
                StatusCode::NO_CONTENT,
            ),
        ] {
            let request = Request::builder()
                .method("PUT")
                .uri("/api/v1/recovery/settings")
                .header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}"))
                .header(ORIGIN, "https://rumahl.dev")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(body))
                .unwrap();
            assert_eq!(
                app.clone().oneshot(request).await.unwrap().status(),
                expected
            );
        }
        let settings = crate::recovery_settings::load(state);
        assert!(!settings.auto_repair);
        assert!(settings.safe_mode);
        assert_eq!(settings.disabled_apps, ["notes"]);
    }

    #[tokio::test]
    async fn safe_mode_rejects_restarts_before_touching_runtime() {
        let directory = tempfile::tempdir().unwrap();
        assert!(
            crate::recovery_settings::update(Some(directory.path()), |s| {
                s.safe_mode = true;
                Ok(())
            })
            .await
        );
        let mut gateway = state(true, "https://weather.apps.rumahl.dev/widget");
        gateway.state_dir = Some(directory.path().to_path_buf());
        let app = router(gateway);
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/recovery/restart")
                    .header(ORIGIN, "https://rumahl.dev")
                    .header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}"))
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        r#"{"target":"app","appId":"example.app","installationId":"unknown"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn host_journal_requires_administrator_access() {
        let app = router(state(true, "https://weather.apps.rumahl.dev/widget"));
        let missing_session = Request::builder()
            .uri("/api/v1/shell/activity/journal?channel=system")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(missing_session).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            app.clone()
                .oneshot(request("/api/v1/shell/activity/journal?channel=system"))
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            app.oneshot(request("/api/v1/recovery/audit?includeApi=true"))
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn recovery_status_components_and_audit_serve_the_health_surface() {
        let app = router(state(true, "https://weather.apps.rumahl.dev/widget"));
        for uri in ["/api/v1/recovery/status", "/api/v1/recovery/components"] {
            assert_eq!(
                app.clone().oneshot(request(uri)).await.unwrap().status(),
                StatusCode::OK,
                "{uri}"
            );
        }
        let body = axum::body::to_bytes(
            app.clone()
                .oneshot(request("/api/v1/recovery/components"))
                .await
                .unwrap()
                .into_body(),
            8192,
        )
        .await
        .unwrap();
        assert!(std::str::from_utf8(&body).unwrap().contains("platform"));
        // Filter validation happens before the store lookup.
        assert_eq!(
            app.clone()
                .oneshot(request("/api/v1/recovery/audit?action=nonsense"))
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
        // Without an audit store the read fails closed, not open.
        assert_eq!(
            app.oneshot(request("/api/v1/recovery/audit?limit=5"))
                .await
                .unwrap()
                .status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[tokio::test]
    async fn recovery_password_session_is_independent_of_os_session_cookie() {
        let directory = tempfile::tempdir().unwrap();
        let auth_path = directory.path().join("recovery-auth.json");
        let password = crate::generate_password_file(&auth_path).unwrap();
        let mut gateway = state(true, "https://weather.apps.rumahl.dev/widget");
        gateway.recovery_auth = Some(Arc::new(crate::RecoveryAuth::new(&auth_path)));
        let app = router(gateway);

        // The OS cookie alone does not open the recovery environment.
        let response = app
            .clone()
            .oneshot(request("/api/v1/recovery/status"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let status = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/recovery/auth")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(status.status(), StatusCode::OK);
        let body = axum::body::to_bytes(status.into_body(), 4096)
            .await
            .unwrap();
        let status: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(status["configured"], true);
        assert_eq!(status["authenticated"], false);

        // Wrong passwords stay unauthorized.
        let login = |body: String| {
            Request::builder()
                .method("POST")
                .uri("/api/v1/recovery/auth")
                .header(ORIGIN, "https://rumahl.dev")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(body))
                .unwrap()
        };
        let response = app
            .clone()
            .oneshot(login(r#"{"password":"wrong-password"}"#.into()))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

        // A valid recovery password issues an independent recovery cookie.
        let response = app
            .clone()
            .oneshot(login(serde_json::json!({"password": password}).to_string()))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let cookie_header = response
            .headers()
            .get(SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(cookie_header.starts_with("__Host-rumahl_rre=v1."));
        assert!(cookie_header.contains("HttpOnly"));
        assert!(cookie_header.contains("SameSite=Strict"));
        let cookie = cookie_header.split(';').next().unwrap().to_owned();
        let mut authenticated = Request::builder().uri("/api/v1/recovery/status");
        authenticated = authenticated.header(COOKIE, cookie.clone());
        let response = app
            .clone()
            .oneshot(authenticated.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);

        // Locking clears only the recovery cookie; the OS session is untouched.
        let lock = Request::builder()
            .method("POST")
            .uri("/api/v1/recovery/lock")
            .header(ORIGIN, "https://rumahl.dev")
            .header(COOKIE, cookie)
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(lock).await.unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let cleared = response
            .headers()
            .get(SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(cleared.contains("__Host-rumahl_rre="));
        assert!(cleared.contains("Max-Age=0"));
    }

    #[tokio::test]
    async fn recovery_host_actions_validate_new_service_and_repair_requests() {
        let directory = tempfile::tempdir().unwrap();
        let auth_path = directory.path().join("recovery-auth.json");
        let password = crate::generate_password_file(&auth_path).unwrap();
        let mut gateway = state(true, "https://weather.apps.rumahl.dev/widget");
        gateway.recovery_auth = Some(Arc::new(crate::RecoveryAuth::new(&auth_path)));
        let app = router(gateway);
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/recovery/auth")
                    .header(ORIGIN, "https://rumahl.dev")
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({"password": password}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let cookie = response
            .headers()
            .get(SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        for (body, expected) in [
            (
                r#"{"action":"restart-service","service":"unknown"}"#,
                StatusCode::BAD_REQUEST,
            ),
            (
                r#"{"action":"restart-service","service":"renderer","extra":true}"#,
                StatusCode::BAD_REQUEST,
            ),
            (
                r#"{"action":"restart-service","service":"renderer"}"#,
                StatusCode::FORBIDDEN,
            ),
            (
                r#"{"action":"restart-service","service":"platform"}"#,
                StatusCode::FORBIDDEN,
            ),
            (
                r#"{"action":"restart-service","service":"apps"}"#,
                StatusCode::FORBIDDEN,
            ),
            (r#"{"action":"restart-services"}"#, StatusCode::FORBIDDEN),
            (
                r#"{"action":"fsck-repair"}"#,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
        ] {
            let request = Request::builder()
                .method("POST")
                .uri("/api/v1/recovery/host")
                .header(ORIGIN, "https://rumahl.dev")
                .header(CONTENT_TYPE, "application/json")
                .header(COOKIE, cookie.clone())
                .body(Body::from(body))
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), expected, "{body}");
        }
    }

    #[tokio::test]
    async fn recovery_password_app_api_controls_runtime_without_account_session() {
        let log = RuntimeLog::default();
        let (mut gateway, installation, directory) = runtime_state(false, log.clone());
        let auth_path = directory.path().join("recovery-auth.json");
        let password = crate::generate_password_file(&auth_path).unwrap();
        gateway.recovery_auth = Some(Arc::new(crate::RecoveryAuth::new(&auth_path)));
        let app = router(gateway);
        let login = Request::builder()
            .method("POST")
            .uri("/api/v1/recovery/auth")
            .header(ORIGIN, "https://rumahl.dev")
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::json!({"password": password}).to_string(),
            ))
            .unwrap();
        let response = app.clone().oneshot(login).await.unwrap();
        let cookie = response
            .headers()
            .get(SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let catalog = Request::builder()
            .uri("/api/v1/recovery/apps")
            .header(COOKIE, cookie.clone())
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(catalog).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 8192)
            .await
            .unwrap();
        assert!(
            std::str::from_utf8(&body)
                .unwrap()
                .contains("com.rumahl.weather")
        );
        let runtime = Request::builder()
            .uri(format!(
                "/api/v1/recovery/apps/com.rumahl.weather/runtime?installationId={installation}"
            ))
            .header(COOKIE, cookie.clone())
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(runtime).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let start = Request::builder()
            .method("POST")
            .uri("/api/v1/recovery/apps/com.rumahl.weather/runtime")
            .header(ORIGIN, "https://rumahl.dev")
            .header(CONTENT_TYPE, "application/json")
            .header(COOKIE, cookie)
            .body(Body::from(
                serde_json::json!({"action":"start","installationId":installation.to_string()})
                    .to_string(),
            ))
            .unwrap();
        let response = app.clone().oneshot(start).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(*log.lock().unwrap(), ["recovery-start"]);
        // A wrong installation is rejected and never reaches the provider.
        let wrong = Request::builder()
            .method("POST")
            .uri("/api/v1/recovery/apps/com.rumahl.weather/runtime")
            .header(ORIGIN, "https://rumahl.dev")
            .header(CONTENT_TYPE, "application/json")
            .header(COOKIE, "__Host-rumahl_rre=invalid")
            .body(Body::from(
                serde_json::json!({"action":"stop","installationId":installation.to_string()})
                    .to_string(),
            ))
            .unwrap();
        let response = app.oneshot(wrong).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn widget_must_be_authorized_and_on_isolated_https_host() {
        let app = router(state(true, "https://weather.apps.rumahl.dev/widget"));
        let response = app
            .clone()
            .oneshot(request(
                "/api/v1/shell/widgets/com.rumahl.weather.widget/frame",
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap();
        assert!(
            std::str::from_utf8(&body)
                .unwrap()
                .contains("weather.apps.rumahl.dev")
        );
        assert_eq!(
            app.clone()
                .oneshot(request("/api/v1/shell/widgets/com.rumahl.hidden/frame"))
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
        let unsafe_app = router(state(true, "https://rumahl.dev/widget"));
        assert_eq!(
            unsafe_app
                .oneshot(request(
                    "/api/v1/shell/widgets/com.rumahl.weather.widget/frame"
                ))
                .await
                .unwrap()
                .status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[test]
    fn websocket_origin_must_match_exact_public_origin() {
        let expected = Url::parse("https://rumahl.dev").unwrap();
        let mut headers = HeaderMap::new();
        assert!(!valid_origin(&headers, &expected));
        headers.insert(ORIGIN, HeaderValue::from_static("https://attacker.example"));
        assert!(!valid_origin(&headers, &expected));
        headers.insert(ORIGIN, HeaderValue::from_static("https://rumahl.dev"));
        assert!(valid_origin(&headers, &expected));
        headers.append(ORIGIN, HeaderValue::from_static("https://rumahl.dev"));
        assert!(!valid_origin(&headers, &expected));
    }

    #[test]
    fn rejects_insecure_configuration_and_frame_urls() {
        assert!(GatewayConfig::new("http://rumahl.dev", "/run/ssr.sock").is_err());
        assert!(GatewayConfig::new("https://rumahl.dev/path", "/run/ssr.sock").is_err());
        assert!(GatewayConfig::new("https://rumahl.dev", "relative.sock").is_err());
        let shell = GatewayConfig::new("https://rumahl.dev", "/run/ssr.sock").unwrap();
        for url in [
            "http://weather.apps.rumahl.dev/widget",
            "https://rumahl.dev/widget",
            "https://user:pass@weather.apps.rumahl.dev/widget",
            "https://weather.apps.rumahl.dev/widget?token=secret",
        ] {
            assert!(safe_frame_url(&shell, url).is_none());
        }
    }

    #[tokio::test]
    async fn profile_route_reads_and_validates_editable_presentation() {
        use base64::engine::general_purpose::STANDARD;
        let avatar = {
            let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x80\0\0\0\x80".to_vec();
            png.extend_from_slice(&[0; 16]);
            png.extend_from_slice(b"\0\0\0\0IEND\xaeB\x60\x82");
            base64::Engine::encode(&STANDARD, &png)
        };

        let sessions = Arc::new(TestSessions(std::sync::Mutex::new(None)));
        let (gateway, owner) = profile_state(Some(sessions.clone()));
        let app = router(gateway);

        let anonymous = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/shell/profile")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);

        let loaded = app
            .clone()
            .oneshot(profile_request("GET", ""))
            .await
            .unwrap();
        assert_eq!(loaded.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(loaded.into_body(), 4096)
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["ownerId"], owner.to_string());
        assert_eq!(value["displayName"], "Example User");
        assert_eq!(value["locale"], "en-US");
        assert_eq!(value["avatar"], "");

        let valid = serde_json::json!({
            "ownerId": owner.to_string(),
            "displayName": "  Alicia  ",
            "locale": "de-DE",
            "avatar": avatar
        })
        .to_string();
        assert_eq!(
            app.clone()
                .oneshot(profile_request("PUT", &valid))
                .await
                .unwrap()
                .status(),
            StatusCode::NO_CONTENT
        );
        let (name, locale, saved) = sessions.0.lock().unwrap().clone().unwrap();
        assert_eq!(name, "Alicia");
        assert_eq!(locale, "de-DE");
        assert_eq!(
            saved.as_deref(),
            Some(
                base64::Engine::decode(&STANDARD, &avatar)
                    .unwrap()
                    .as_slice()
            )
        );

        for (mutation, expected) in [
            (
                serde_json::json!({"ownerId": "someone-else"}),
                StatusCode::CONFLICT,
            ),
            (
                serde_json::json!({"locale": "fr-FR"}),
                StatusCode::BAD_REQUEST,
            ),
            (
                serde_json::json!({"avatar": "not-an-image"}),
                StatusCode::BAD_REQUEST,
            ),
            (
                serde_json::json!({"role": "owner"}),
                StatusCode::BAD_REQUEST,
            ),
        ] {
            let mut body = serde_json::json!({
                "ownerId": owner.to_string(),
                "displayName": "Alicia",
                "locale": "en-US",
                "avatar": ""
            });
            let object = body.as_object_mut().unwrap();
            for (key, value) in mutation.as_object().unwrap() {
                object.insert(key.clone(), value.clone());
            }
            assert_eq!(
                app.clone()
                    .oneshot(profile_request("PUT", &body.to_string()))
                    .await
                    .unwrap()
                    .status(),
                expected
            );
        }

        let wrong_type = Request::builder()
            .method("PUT")
            .uri("/api/v1/shell/profile")
            .header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}"))
            .header(ORIGIN, "https://rumahl.dev")
            .header(CONTENT_TYPE, "text/plain")
            .body(Body::from(valid))
            .unwrap();
        assert_eq!(
            app.clone().oneshot(wrong_type).await.unwrap().status(),
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        );

        let foreign = Request::builder()
            .method("PUT")
            .uri("/api/v1/shell/profile")
            .header(COOKIE, format!("{SESSION_COOKIE}={TOKEN}"))
            .header(ORIGIN, "https://attacker.example")
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::json!({
                    "ownerId": owner.to_string(),
                    "displayName": "Alicia",
                    "locale": "en-US",
                    "avatar": ""
                })
                .to_string(),
            ))
            .unwrap();
        assert_eq!(
            app.clone().oneshot(foreign).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );

        let (without_sessions, other_owner) = profile_state(None);
        let app = router(without_sessions);
        assert_eq!(
            app.clone()
                .oneshot(profile_request("GET", ""))
                .await
                .unwrap()
                .status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        let other_valid = serde_json::json!({
            "ownerId": other_owner.to_string(),
            "displayName": "Alicia",
            "locale": "en-US",
            "avatar": ""
        })
        .to_string();
        assert_eq!(
            app.clone()
                .oneshot(profile_request("PUT", &other_valid))
                .await
                .unwrap()
                .status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
    #[test]
    fn dynamic_host_sources_allow_new_addresses_and_origins() {
        let directory = tempfile::tempdir().unwrap();
        let hosts = directory.path().join("hosts");
        let ips = directory.path().join("ips");
        std::fs::write(&hosts, "rumahl.local\n").unwrap();
        std::fs::write(&ips, "").unwrap();
        let mut config = GatewayConfig::new(
            "https://rumahl.home.arpa",
            directory.path().join("ssr.sock"),
        )
        .unwrap();
        config.set_dynamic_host_sources(&hosts, &ips);
        assert!(config.accepts_authority("rumahl.local"));
        assert!(!config.accepts_authority("10.0.2.15"));
        assert!(!config.accepts_authority("4.4.4.4"));
        std::fs::write(&ips, "10.0.2.15\nfd00::1\n").unwrap();
        assert!(config.accepts_authority("10.0.2.15:8443"));
        assert!(config.accepts_authority("[fd00::1]"));
        let mut headers = HeaderMap::new();
        headers.insert(ORIGIN, HeaderValue::from_static("https://10.0.2.15"));
        assert!(config.accepts_origin(&headers));
        headers.insert(ORIGIN, HeaderValue::from_static("https://evil.example"));
        assert!(!config.accepts_origin(&headers));
    }

    #[test]
    fn http_origins_and_cookies_follow_the_request_scheme() {
        let directory = tempfile::tempdir().unwrap();
        let mut config = GatewayConfig::new(
            "https://rumahl.home.arpa",
            directory.path().join("ssr.sock"),
        )
        .unwrap();
        config
            .add_allowed_origins([
                "http://rumahl.home.arpa".to_owned(),
                "http://10.0.2.15".to_owned(),
            ])
            .unwrap();
        let mut origin = HeaderMap::new();
        origin.insert(ORIGIN, HeaderValue::from_static("http://10.0.2.15"));
        assert!(config.accepts_origin(&origin));
        origin.insert(ORIGIN, HeaderValue::from_static("http://evil.example"));
        assert!(!config.accepts_origin(&origin));

        let mut https = HeaderMap::new();
        https.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        let cookie = session_cookie_header("token", 3600, &https);
        assert!(cookie.starts_with("__Host-rumahl_session=token;"));
        assert!(cookie.contains("Secure"));
        assert!(clear_session_cookie_header(&https).starts_with("__Host-rumahl_session=;"));

        let mut http = HeaderMap::new();
        http.insert("x-forwarded-proto", HeaderValue::from_static("http"));
        let cookie = session_cookie_header("token", 3600, &http);
        assert!(cookie.starts_with("rumahl_session=token;"));
        assert!(!cookie.contains("Secure"));
        assert!(clear_session_cookie_header(&http).starts_with("rumahl_session=;"));
    }
}
