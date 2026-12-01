//! Browser-owned login forms and session cookies, independent of the renderer.
use crate::server::{authenticate, credential, secure_headers};
use crate::{GatewayState, ShellBackendError};
use axum::{
    Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Query, State},
    http::{
        HeaderMap, HeaderValue, StatusCode,
        header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE, SET_COOKIE},
    },
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use rumahl_core::UserId;
use std::sync::Arc;
use zeroize::Zeroizing;

pub const SESSION_SECONDS: u64 = 12 * 60 * 60;

/// Public profile information shown on the OS sign-in screen.
pub struct LoginAccount {
    pub username: String,
    pub display_name: String,
}

/// Implementations persist and revoke both OS sessions and opaque credentials.
/// Secrets must never appear in Debug, logs, URLs or renderer payloads.
pub trait BrowserSessions: Send + Sync + 'static {
    fn login_accounts(&self) -> Result<Vec<LoginAccount>, ShellBackendError> {
        Ok(Vec::new())
    }

    fn login(
        &self,
        username: &str,
        password: String,
    ) -> Result<Zeroizing<String>, ShellBackendError>;

    /// Login that also reports the session's lifetime in seconds, so the
    /// cookie can match the policy-resolved expiry instead of a constant.
    fn login_session(
        &self,
        username: &str,
        password: String,
    ) -> Result<(Zeroizing<String>, u64), ShellBackendError> {
        self.login(username, password)
            .map(|token| (token, SESSION_SECONDS))
    }
    /// Re-checks the account password without creating a new session. Used to
    /// gate security-sensitive changes such as the exposure mode.
    fn reauthenticate(&self, user_id: UserId, password: String) -> Result<(), ShellBackendError>;
    fn logout(&self, credential: &str) -> Result<(), ShellBackendError>;
}

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new()
        .route("/login", get(login_page).post(login))
        .route("/setup", post(setup_submit))
        // Wi-Fi from the unprovisioned setup page. Available only while the
        // device has no account, and only from the device origin.
        .route("/setup/wifi", get(setup_wifi_state).post(setup_wifi_action))
        // Install the running image onto a disk from the setup wizard.
        .route(
            "/setup/installer",
            get(setup_installer_state).post(setup_installer_action),
        )
        .route("/login/appearance.js", get(login_appearance))
        .route("/login/setup.js", get(login_setup))
        .route("/login/wallpaper.jpg", get(login_wallpaper))
        .route("/logout", get(logout_page).post(logout))
        .route(
            "/api/v1/shell/reauthenticate",
            post(reauthenticate).layer(DefaultBodyLimit::max(2048)),
        )
        .layer(DefaultBodyLimit::max(8192))
}

/// Unlocking the lock screen. The session stays valid; only the password is
/// checked again. Responses are intentionally indistinguishable from a failed
/// login except for the status code, and the attempt is audited.
async fn reauthenticate(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !crate::server::valid_origin(&headers, &state.config.public_origin) {
        return crate::server::error(StatusCode::FORBIDDEN);
    }
    if headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return crate::server::error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let token = match credential(&headers) {
        Ok(token) => token,
        Err(_) => return crate::server::error(StatusCode::UNAUTHORIZED),
    };
    let identity = match authenticate(&state, &token).await {
        Ok(identity) => identity,
        Err(_) => return crate::server::error(StatusCode::UNAUTHORIZED),
    };
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        password: String,
    }
    let Ok(request) = serde_json::from_slice::<Request>(&body) else {
        return crate::server::error(StatusCode::BAD_REQUEST);
    };
    if request.password.is_empty() || request.password.len() > 1024 {
        return crate::server::error(StatusCode::BAD_REQUEST);
    }
    let Some(sessions) = state.browser_sessions.clone() else {
        return crate::server::error(StatusCode::SERVICE_UNAVAILABLE);
    };
    // Bound the expensive password hash exactly like the login endpoint.
    let Ok(permit) = state.login_slots.clone().try_acquire_owned() else {
        return crate::server::error(StatusCode::TOO_MANY_REQUESTS);
    };
    let user = identity.user_id;
    let mut password = Zeroizing::new(request.password);
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        sessions.reauthenticate(user, std::mem::take(&mut *password))
    })
    .await;
    let outcome = match result {
        Ok(Ok(())) => rumahl_core::AuditOutcome::Success,
        _ => rumahl_core::AuditOutcome::Denied,
    };
    crate::server::record_audit(
        &state,
        rumahl_core::AuditActor::User(user),
        if outcome == rumahl_core::AuditOutcome::Success {
            rumahl_core::AuditAction::Reauthenticate
        } else {
            rumahl_core::AuditAction::ReauthenticateFailed
        },
        outcome,
        Some("lock-screen"),
    );
    match result {
        Ok(Ok(())) => {
            let mut response = axum::Json(serde_json::json!({ "ok": true })).into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(ShellBackendError::Unauthorized)) => crate::server::error(StatusCode::FORBIDDEN),
        _ => crate::server::error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn login_setup() -> Response {
    let mut response = (
        [
            (CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (axum::http::header::CACHE_CONTROL, "no-store"),
        ],
        include_str!("login-setup.js"),
    )
        .into_response();
    secure_headers(&mut response);
    response
}

async fn login_wallpaper() -> Response {
    let mut response = (
        [(CONTENT_TYPE, "image/jpeg")],
        include_bytes!("../assets/login-wallpaper.jpg").as_slice(),
    )
        .into_response();
    secure_headers(&mut response);
    response
}

// A blocking, same-origin script restores presentation before first paint.
// It has no access to account data and does not participate in authentication.
async fn login_appearance() -> Response {
    let mut response = (
        [(CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("login-appearance.js"),
    )
        .into_response();
    secure_headers(&mut response);
    response
}

pub(crate) fn login_redirect() -> Response {
    let mut response = Redirect::to("/login").into_response();
    secure_headers(&mut response);
    response
}

/// Same-host shell targets only; never bounce through API/auth/resource routes.
pub(crate) fn valid_shell_target(target: &str) -> bool {
    if target.len() > 2048
        || !target.starts_with('/')
        || target.starts_with("//")
        || target
            .chars()
            .any(|c| c.is_control() || c == '\\' || c == '#' || c == ' ')
    {
        return false;
    }
    let Ok(url) = url::Url::parse(&format!("https://shell.invalid{target}")) else {
        return false;
    };
    let first = url.path().split('/').nth(1).unwrap_or("");
    !first.contains('%')
        && !first.starts_with('.')
        && !first.starts_with('@')
        && ![
            "api",
            "assets",
            "shell",
            "login",
            "logout",
            "recovery",
            "oauth2",
            "src",
            "node_modules",
            "favicon.ico",
            "robots.txt",
            "manifest.webmanifest",
            "service-worker.js",
            "os-client.js",
            "offline",
            "splash",
        ]
        .contains(&first)
}

pub(crate) fn login_redirect_to(target: &str) -> Response {
    if target == "/" || !valid_shell_target(target) {
        return login_redirect();
    }
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("next", target)
        .finish();
    let mut response = Redirect::to(&format!("/login?{query}")).into_response();
    secure_headers(&mut response);
    response
}

async fn login_page(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<std::collections::BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if state.browser_sessions.is_none() {
        return failure(StatusCode::SERVICE_UNAVAILABLE);
    }
    let next = query
        .get("next")
        .filter(|target| valid_shell_target(target))
        .map_or("/", String::as_str);
    let sessions = Arc::clone(state.browser_sessions.as_ref().unwrap());
    let accounts = match tokio::task::spawn_blocking(move || sessions.login_accounts()).await {
        Ok(Ok(accounts)) => accounts,
        _ => return failure(StatusCode::SERVICE_UNAVAILABLE),
    };
    let selected = query.get("user").map(String::as_str);
    let addresses = display_addresses(&state.config);
    let setup_done = query.get("setup").is_some_and(|value| value == "done");
    let setup_view = accounts.is_empty().then_some(SetupView {
        step: 1,
        errors: &[],
        username: "",
        display_name: "",
        hostname: "",
        network: crate::network_status::summary(),
    });
    render_page(
        &headers,
        false,
        false,
        next,
        &accounts,
        selected,
        &addresses,
        setup_view.as_ref(),
        setup_done,
    )
}

async fn logout_page(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    page(&headers, true, false, &display_addresses(&state.config))
}

/// The setup surface closes as soon as the first account exists. A Wi-Fi
/// request must not become a backdoor into a provisioned device.
async fn setup_unprovisioned(state: &Arc<GatewayState>) -> bool {
    let Some(sessions) = state.browser_sessions.clone() else {
        return false;
    };
    tokio::task::spawn_blocking(move || {
        sessions
            .login_accounts()
            .map(|accounts| accounts.is_empty())
            .unwrap_or(false)
    })
    .await
    .unwrap_or(false)
}

fn setup_json(value: serde_json::Value) -> Response {
    let mut response = axum::Json(value).into_response();
    secure_headers(&mut response);
    response
}

fn setup_json_error(status: StatusCode, code: &str) -> Response {
    let mut response = axum::Json(serde_json::json!({ "error": code })).into_response();
    *response.status_mut() = status;
    secure_headers(&mut response);
    response
}

async fn setup_wifi_state(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    let _ = headers;
    if !setup_unprovisioned(&state).await {
        return setup_json_error(StatusCode::NOT_FOUND, "setup-complete");
    }
    setup_json(crate::network_wifi::wifi_state(false, None).await)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SetupWifiRequest {
    action: String,
    interface: Option<String>,
    ssid: Option<String>,
    passphrase: Option<String>,
}

async fn setup_wifi_action(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return setup_json_error(StatusCode::FORBIDDEN, "invalid-origin");
    }
    if headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return setup_json_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported-media-type");
    }
    if !setup_unprovisioned(&state).await {
        return setup_json_error(StatusCode::NOT_FOUND, "setup-complete");
    }
    let Ok(request) = serde_json::from_slice::<SetupWifiRequest>(&body) else {
        return setup_json_error(StatusCode::BAD_REQUEST, "invalid-request");
    };
    if request
        .interface
        .as_deref()
        .is_some_and(|value| value.len() > 15)
    {
        return setup_json_error(StatusCode::BAD_REQUEST, "invalid-interface");
    }
    match request.action.as_str() {
        "scan" => setup_json(crate::network_wifi::wifi_state(true, None).await),
        "connect" => {
            let (Some(ssid), passphrase) = (request.ssid, request.passphrase.unwrap_or_default())
            else {
                return setup_json_error(StatusCode::BAD_REQUEST, "invalid-ssid");
            };
            if ssid.is_empty() || ssid.len() > 32 || passphrase.len() > 63 {
                return setup_json_error(StatusCode::BAD_REQUEST, "invalid-request");
            }
            let result =
                crate::network_wifi::wifi_connect(request.interface, ssid, passphrase).await;
            setup_json(result)
        }
        "disconnect" => setup_json(crate::network_wifi::wifi_disconnect(request.interface).await),
        _ => setup_json_error(StatusCode::BAD_REQUEST, "invalid-action"),
    }
}

async fn installer_broker(payload: serde_json::Value) -> serde_json::Value {
    match tokio::task::spawn_blocking(move || crate::host_config::request(&payload)).await {
        Ok(Ok(value)) => value,
        _ => serde_json::json!({
            "ok": false,
            "available": false,
            "error": "unavailable",
        }),
    }
}

async fn setup_installer_state(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
) -> Response {
    let _ = headers;
    if !setup_unprovisioned(&state).await {
        return setup_json_error(StatusCode::NOT_FOUND, "setup-complete");
    }
    setup_json(installer_broker(serde_json::json!({"op": "installer-status"})).await)
}

async fn setup_installer_action(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return setup_json_error(StatusCode::FORBIDDEN, "invalid-origin");
    }
    if headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        != Some("application/json")
    {
        return setup_json_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported-media-type");
    }
    if !setup_unprovisioned(&state).await {
        return setup_json_error(StatusCode::NOT_FOUND, "setup-complete");
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "camelCase")]
    struct StartRequest {
        action: String,
        disk: Option<String>,
    }
    let Ok(request) = serde_json::from_slice::<StartRequest>(&body) else {
        return setup_json_error(StatusCode::BAD_REQUEST, "invalid-request");
    };
    if request.action != "start" {
        return setup_json_error(StatusCode::BAD_REQUEST, "invalid-action");
    }
    let Some(disk) = request.disk else {
        return setup_json_error(StatusCode::BAD_REQUEST, "invalid-disk");
    };
    let result = installer_broker(serde_json::json!({
        "op": "installer-start",
        "disk": disk,
    }))
    .await;
    setup_json(result)
}

/// First-device setup in the browser: only available while no account exists.
async fn setup_submit(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return failure(StatusCode::FORBIDDEN);
    }
    let Some(admin) = state.admin.clone() else {
        return failure(StatusCode::NOT_IMPLEMENTED);
    };
    if headers
        .get(CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .map(|v| v.split(';').next().unwrap_or("").trim())
        != Some("application/x-www-form-urlencoded")
    {
        return failure(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let mut username = None;
    let mut display = None;
    let mut hostname = None;
    let mut password = None;
    let mut confirm = None;
    for (key, value) in url::form_urlencoded::parse(&body) {
        match key.as_ref() {
            "username" if username.is_none() => username = Some(value.into_owned()),
            "displayName" if display.is_none() => display = Some(value.into_owned()),
            "hostname" if hostname.is_none() => hostname = Some(value.into_owned()),
            "password" if password.is_none() => password = Some(Zeroizing::new(value.into_owned())),
            "confirm" if confirm.is_none() => confirm = Some(Zeroizing::new(value.into_owned())),
            _ => return failure(StatusCode::BAD_REQUEST),
        }
    }
    let (Some(username), Some(password), Some(confirm)) = (username, password, confirm) else {
        return failure(StatusCode::BAD_REQUEST);
    };
    if username.len() > 128 || display.as_deref().is_some_and(|value| value.len() > 128) {
        return failure(StatusCode::BAD_REQUEST);
    }
    let display = display
        .map(|value| value.trim().to_owned())
        .unwrap_or_default();
    // An empty device name is valid: the first-boot default stays in place.
    let hostname = hostname
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let mut errors: Vec<SetupFieldError> = Vec::new();
    if !valid_setup_username(&username) {
        errors.push(SetupFieldError {
            field: "username",
            message: setup_message(&headers, SetupError::Username),
        });
    }
    if password.chars().count() < 6 {
        errors.push(SetupFieldError {
            field: "password",
            message: setup_message(&headers, SetupError::ShortPassword),
        });
    }
    if password.chars().count() > 1024 {
        errors.push(SetupFieldError {
            field: "password",
            message: setup_message(&headers, SetupError::LongPassword),
        });
    }
    if *password != *confirm {
        errors.push(SetupFieldError {
            field: "confirm",
            message: setup_message(&headers, SetupError::Mismatch),
        });
    }
    if let Some(hostname) = hostname.as_deref()
        && !valid_setup_hostname(hostname)
    {
        errors.push(SetupFieldError {
            field: "hostname",
            message: setup_message(&headers, SetupError::Hostname),
        });
    }
    if !errors.is_empty() {
        let step = if errors.iter().all(|error| error.field == "hostname") {
            4
        } else {
            2
        };
        return setup_error(
            &state,
            &headers,
            &errors,
            step,
            &username,
            &display,
            hostname.as_deref().unwrap_or(""),
        );
    }
    // Bound the expensive password hash like the login endpoint.
    let Ok(permit) = state.login_slots.clone().try_acquire_owned() else {
        return failure(StatusCode::TOO_MANY_REQUESTS);
    };
    let display = if display.is_empty() {
        username.clone()
    } else {
        display
    };
    let error_username = username.clone();
    let error_display = display.clone();
    let session_username = username.clone();
    let session_password = Zeroizing::new(password.to_string());
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        admin.provision_device(
            &username,
            &display,
            password.to_string(),
            hostname.as_deref(),
        )
    })
    .await;
    match result {
        Ok(Ok(_)) => {
            // Seamless handoff: the account was just created by this browser, so
            // sign in immediately and start the first-run welcome on the desktop.
            match start_setup_session(&state, &session_username, session_password).await {
                Some((token, lifetime)) => {
                    let cookie = format!(
                        "__Host-rumahl_session={token}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age={lifetime}"
                    );
                    let Ok(mut cookie) = HeaderValue::from_str(&cookie) else {
                        return Redirect::to("/login?setup=done").into_response();
                    };
                    cookie.set_sensitive(true);
                    let mut response = Redirect::to("/").into_response();
                    response.headers_mut().insert(SET_COOKIE, cookie);
                    secure_headers(&mut response);
                    response
                }
                None => Redirect::to("/login?setup=done").into_response(),
            }
        }
        Ok(Err(crate::admin::AdminError::Forbidden)) => Redirect::to("/login").into_response(),
        Ok(Err(crate::admin::AdminError::Invalid)) => {
            let errors = [SetupFieldError {
                field: "password",
                message: setup_message(&headers, SetupError::Invalid),
            }];
            setup_error(
                &state,
                &headers,
                &errors,
                2,
                &error_username,
                &error_display,
                "",
            )
        }
        _ => failure(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[derive(Clone, Copy)]
enum SetupError {
    Username,
    ShortPassword,
    LongPassword,
    Mismatch,
    Hostname,
    Invalid,
}

fn valid_setup_username(value: &str) -> bool {
    let normalized = value.trim().to_ascii_lowercase();
    let mut characters = normalized.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    normalized.len() <= 64
        && first.is_ascii_alphanumeric()
        && normalized
            .chars()
            .next_back()
            .is_some_and(|last| last.is_ascii_alphanumeric())
        && normalized.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
}

async fn start_setup_session(
    state: &Arc<GatewayState>,
    username: &str,
    password: Zeroizing<String>,
) -> Option<(String, u64)> {
    let sessions = state.browser_sessions.clone()?;
    let permit = state.login_slots.clone().try_acquire_owned().ok()?;
    let username = username.to_owned();
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        sessions.login_session(&username, password.to_string())
    })
    .await;
    match result {
        Ok(Ok((token, lifetime))) => Some((token.as_str().to_owned(), lifetime)),
        _ => None,
    }
}

fn valid_setup_hostname(value: &str) -> bool {
    value.len() <= 63
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.')
        && !value.starts_with('-')
        && !value.ends_with('-')
}

fn setup_message(headers: &HeaderMap, error: SetupError) -> &'static str {
    let de = std::env::var("RUMAHL_LOCALE")
        .map(|value| value.to_ascii_lowercase().starts_with("de"))
        .unwrap_or(false);
    let _ = headers;
    match (de, error) {
        (true, SetupError::Username) => {
            "Der Benutzername muss mit einem Buchstaben oder einer Zahl beginnen und enden; erlaubt sind a-z, 0-9, Punkt, Unterstrich und Bindestrich."
        }
        (true, SetupError::ShortPassword) => "Das Passwort muss mindestens 6 Zeichen lang sein.",
        (true, SetupError::LongPassword) => "Das Passwort ist zu lang (maximal 1024 Zeichen).",
        (true, SetupError::Mismatch) => "Die Passwörter stimmen nicht überein.",
        (true, SetupError::Hostname) => {
            "Der Gerätename darf nur Buchstaben, Zahlen, Punkt und Bindestrich enthalten."
        }
        (true, SetupError::Invalid) => {
            "Das Passwort ist zu häufig oder die Eingaben sind ungültig."
        }
        (false, SetupError::Username) => {
            "The username must start and end with a letter or digit; allowed characters are a-z, 0-9, dot, underscore and hyphen."
        }
        (false, SetupError::ShortPassword) => "The password must be at least 6 characters long.",
        (false, SetupError::LongPassword) => "The password is too long (1024 characters maximum).",
        (false, SetupError::Mismatch) => "The passwords do not match.",
        (false, SetupError::Hostname) => {
            "The device name may only contain letters, digits, dots and hyphens."
        }
        (false, SetupError::Invalid) => "The password is too common or the input is invalid.",
    }
}

fn setup_error(
    state: &Arc<GatewayState>,
    headers: &HeaderMap,
    errors: &[SetupFieldError],
    step: u8,
    username: &str,
    display_name: &str,
    hostname: &str,
) -> Response {
    let view = SetupView {
        step,
        errors,
        username,
        display_name,
        hostname,
        network: crate::network_status::summary(),
    };
    render_page(
        headers,
        false,
        false,
        "/",
        &[],
        None,
        &display_addresses(&state.config),
        Some(&view),
        false,
    )
}

async fn login(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return failure(StatusCode::FORBIDDEN);
    }
    let Some(sessions) = &state.browser_sessions else {
        return failure(StatusCode::SERVICE_UNAVAILABLE);
    };
    if headers
        .get(CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .map(|v| v.split(';').next().unwrap_or("").trim())
        != Some("application/x-www-form-urlencoded")
    {
        return failure(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let mut username = None;
    let mut password = None;
    let mut next = None;
    for (key, value) in url::form_urlencoded::parse(&body) {
        match key.as_ref() {
            "username" if username.is_none() => username = Some(value.into_owned()),
            "password" if password.is_none() => password = Some(Zeroizing::new(value.into_owned())),
            "next" if next.is_none() && valid_shell_target(&value) => {
                next = Some(value.into_owned())
            }
            _ => return failure(StatusCode::BAD_REQUEST),
        }
    }
    let next = next.as_deref().unwrap_or("/");
    let (Some(username), Some(mut password)) = (username, password) else {
        return failure(StatusCode::BAD_REQUEST);
    };
    if username.len() > 128 {
        return failure(StatusCode::BAD_REQUEST);
    }
    // Bound expensive password hashes even when requests are canceled.
    let Ok(permit) = state.login_slots.clone().try_acquire_owned() else {
        return failure(StatusCode::TOO_MANY_REQUESTS);
    };
    let selected_username = username.clone();
    let sessions = Arc::clone(sessions);
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        sessions.login_session(&username, std::mem::take(&mut *password))
    })
    .await;
    match result {
        Ok(Ok((token, lifetime))) => {
            let cookie = Zeroizing::new(format!(
                "__Host-rumahl_session={}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age={lifetime}",
                token.as_str()
            ));
            let Ok(mut cookie) = HeaderValue::from_str(&cookie) else {
                return failure(StatusCode::SERVICE_UNAVAILABLE);
            };
            cookie.set_sensitive(true);
            let mut response = if headers.get("accept").and_then(|value| value.to_str().ok())
                == Some("application/json")
            {
                axum::Json(serde_json::json!({ "next": next })).into_response()
            } else {
                Redirect::to(next).into_response()
            };
            response.headers_mut().insert(SET_COOKIE, cookie);
            secure_headers(&mut response);
            response
        }
        Ok(Err(ShellBackendError::Unauthorized)) => {
            let mut response = render_page(
                &headers,
                false,
                true,
                next,
                &[],
                Some(&selected_username),
                &display_addresses(&state.config),
                None,
                false,
            );
            *response.status_mut() = StatusCode::UNAUTHORIZED;
            response
        }
        _ => failure(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn logout(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if !state.config.accepts_origin(&headers) {
        return failure(StatusCode::FORBIDDEN);
    }
    let Some(sessions) = &state.browser_sessions else {
        return failure(StatusCode::SERVICE_UNAVAILABLE);
    };
    if let Ok(token) = credential(&headers) {
        // The session's memory-only app grants die with it.
        if let Ok(identity) = authenticate(&state, &token).await
            && let Some(apps) = state.apps.as_ref()
        {
            apps.session_ended(identity.session_id);
        }
        let sessions = Arc::clone(sessions);
        if !matches!(
            tokio::task::spawn_blocking(move || sessions.logout(&token)).await,
            Ok(Ok(()))
        ) {
            return failure(StatusCode::SERVICE_UNAVAILABLE);
        }
    }
    let mut response = login_redirect();
    response.headers_mut().insert(
        SET_COOKIE,
        HeaderValue::from_static(
            "__Host-rumahl_session=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0",
        ),
    );
    response
}

fn failure(status: StatusCode) -> Response {
    let mut response = (status, "Request unavailable. / Anfrage nicht verfügbar.").into_response();
    secure_headers(&mut response);
    response
}

fn page(headers: &HeaderMap, logout: bool, invalid: bool, addresses: &[String]) -> Response {
    page_with_next(headers, logout, invalid, "/", addresses)
}

fn page_with_next(
    headers: &HeaderMap,
    logout: bool,
    invalid: bool,
    next: &str,
    addresses: &[String],
) -> Response {
    render_page(
        headers,
        logout,
        invalid,
        next,
        &[],
        Some(""),
        addresses,
        None,
        false,
    )
}

fn display_addresses(config: &crate::server::GatewayConfig) -> Vec<String> {
    config
        .allowed_origins
        .iter()
        .map(|origin| origin.origin().ascii_serialization())
        .collect()
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\'', "&#39;")
}

struct SetupFieldError {
    field: &'static str,
    message: &'static str,
}

struct SetupView<'a> {
    step: u8,
    errors: &'a [SetupFieldError],
    username: &'a str,
    display_name: &'a str,
    hostname: &'a str,
    network: crate::network_status::NetworkSummary,
}

fn setup_field_error(view: &SetupView<'_>, field: &str) -> String {
    view.errors
        .iter()
        .find(|error| error.field == field)
        .map(|error| {
            format!(
                r#"<p class="setup-field-error" id="setup-{field}-error">{}</p>"#,
                escape(error.message)
            )
        })
        .unwrap_or_default()
}

fn setup_page_content(view: &SetupView<'_>, de: bool) -> String {
    let step = view.step.clamp(1, 4);
    let (welcome, account, network, device) = if de {
        ("Willkommen", "Konto", "Netzwerk", "Gerät")
    } else {
        ("Welcome", "Account", "Network", "Device")
    };
    let progress = [(1u8, welcome), (2, account), (3, network), (4, device)]
        .iter()
        .map(|(index, label)| {
            let state = if *index < step {
                "done"
            } else if *index == step {
                "current"
            } else {
                "todo"
            };
            format!(r#"<li data-state="{state}"><span aria-hidden="true"></span>{label}</li>"#)
        })
        .collect::<String>();
    let summary = if view.errors.is_empty() {
        String::new()
    } else {
        let items = view
            .errors
            .iter()
            .map(|error| {
                let target = if error.field.is_empty() {
                    "setup-form"
                } else {
                    error.field
                };
                format!(
                    r##"<li><a href="#setup-{target}">{}</a></li>"##,
                    escape(error.message)
                )
            })
            .collect::<String>();
        format!(
            r#"<div class="setup-summary" role="alert"><strong>{}</strong><ul>{items}</ul></div>"#,
            if de {
                "Bitte prüfe deine Eingaben."
            } else {
                "Please check your input."
            }
        )
    };
    let messages = if de {
        (
            "Der Benutzername muss mit einem Buchstaben oder einer Zahl beginnen und enden.",
            "Das Passwort muss mindestens 6 Zeichen lang sein.",
            "Die Passwörter stimmen nicht überein.",
            "Der Gerätename darf nur Buchstaben, Zahlen, Punkt und Bindestrich enthalten.",
            "Schwach",
            "Okay",
            "Stark",
            "Passwort anzeigen",
            "Passwort verbergen",
        )
    } else {
        (
            "The username must start and end with a letter or digit.",
            "The password must be at least 6 characters long.",
            "The passwords do not match.",
            "The device name may only contain letters, digits, dots and hyphens.",
            "Weak",
            "Okay",
            "Strong",
            "Show password",
            "Hide password",
        )
    };
    let username_value = escape(view.username);
    let display_value = escape(view.display_name);
    let hostname_value = escape(view.hostname);
    let username_error = setup_field_error(view, "username");
    let password_error = setup_field_error(view, "password");
    let confirm_error = setup_field_error(view, "confirm");
    let hostname_error = setup_field_error(view, "hostname");
    let account_summary = format!(
        r#"<div class="setup-account-card"><span>Administrator</span><strong data-summary-username>{username_value}</strong><small data-summary-display>{display_value}</small></div>"#
    );
    let network = &view.network;
    let network_mode = match network.mode {
        crate::network_status::NetworkMode::Automatic => {
            if de {
                "Automatisch (DHCP)"
            } else {
                "Automatic (DHCP)"
            }
        }
        crate::network_status::NetworkMode::SelfAssigned => {
            if de {
                "Selbst vergeben (169.254.0.0/16)"
            } else {
                "Self-assigned (169.254.0.0/16)"
            }
        }
        crate::network_status::NetworkMode::None => {
            if de {
                "Noch keine Adresse"
            } else {
                "No address yet"
            }
        }
    };
    let network_addresses = if network.addresses.is_empty() {
        format!(
            "<span class=\"setup-network-empty\">{}</span>",
            if de {
                "Warte auf eine Adresse …"
            } else {
                "Waiting for an address …"
            }
        )
    } else {
        let items = network
            .addresses
            .iter()
            .map(|address| format!("<li><code>{}</code></li>", escape(address)))
            .collect::<String>();
        format!(r#"<ul class="setup-network-list">{items}</ul>"#)
    };
    let mut network_details = String::new();
    if let Some(gateway) = network.gateway.as_deref() {
        network_details.push_str(&format!(
            "<div><dt>Gateway</dt><dd>{}</dd></div>",
            escape(gateway)
        ));
    }
    if !network.dns.is_empty() {
        network_details.push_str(&format!(
            "<div><dt>DNS</dt><dd>{}</dd></div>",
            escape(&network.dns.join(", "))
        ));
    }
    let network_details = if network_details.is_empty() {
        String::new()
    } else {
        format!(r#"<dl class="setup-network-details">{network_details}</dl>"#)
    };
    let network_note = if network.self_assigned() {
        if de {
            "Kein DHCP-Server hat geantwortet. Das Gerät hat sich selbst eine Link-Local-Adresse gegeben, damit du es weiterhin im Netzwerk erreichen kannst."
        } else {
            "No DHCP server answered. The device assigned itself a link-local address so it stays reachable on the network."
        }
    } else if de {
        "Die Adresse wurde automatisch bezogen. Öffne sie von einem anderen Gerät im selben Netzwerk."
    } else {
        "The address was obtained automatically. Open it from another device on the same network."
    };
    let step_labels = if de {
        (
            "Schritt {step} von 4",
            "Weiter",
            "Zurück",
            "Gerät einrichten",
            "Einrichtung",
            "Du kannst diese Seite jederzeit erneut öffnen.",
        )
    } else {
        (
            "Step {step} of 4",
            "Continue",
            "Back",
            "Create device",
            "Setup",
            "You can reopen this page at any time.",
        )
    };
    let install_block;
    {
        let install = if de {
            (
                "Auf diesem Gerät installieren",
                "Dieses Medium kann rumahl OS auf eine interne Festplatte schreiben. Alle Daten auf der gewählten Festplatte werden gelöscht.",
                "Datenträger suchen",
                "Ich verstehe, dass die gewählte Festplatte vollständig gelöscht wird.",
                "Löschen und installieren",
                "Keine geeignete Festplatte gefunden.",
                "Die Installation ist auf diesem Medium nicht verfügbar.",
                "Installation läuft … Das Gerät nicht ausschalten.",
                "Fertig. Entferne das Installationsmedium und starte das Gerät neu.",
                "Die Installation ist fehlgeschlagen.",
            )
        } else {
            (
                "Install on this device",
                "This medium can write rumahl OS to an internal disk. Every file on the selected disk is erased.",
                "Find disks",
                "I understand that the selected disk will be erased completely.",
                "Erase and install",
                "No suitable disk found.",
                "Installation is not available on this medium.",
                "Installing … do not power off the device.",
                "Done. Remove the installation medium and restart the device.",
                "Installation failed.",
            )
        };
        install_block = format!(
            r#"<div class="setup-install" data-setup-install hidden data-msg-empty="{empty}" data-msg-unsupported="{unsupported}" data-msg-installing="{installing}" data-msg-done="{done}" data-msg-failed="{failed}"><div class="setup-install-head"><strong>{title}</strong><button type="button" class="btn btn--secondary btn--small" data-install-scan>{scan}</button></div><p class="setup-install-status" data-install-status>{hint}</p><ul class="setup-install-disks" data-install-disks hidden></ul><label class="setup-install-confirm" data-install-confirm hidden><input type="checkbox" data-install-accept><span>{confirm}</span></label><div class="setup-install-actions" data-install-actions hidden><button type="button" class="btn btn--primary btn--small" data-install-start disabled>{start}</button></div><p class="setup-field-error" data-install-error hidden role="alert"></p></div>"#,
            title = escape(install.0),
            hint = escape(install.1),
            scan = escape(install.2),
            confirm = escape(install.3),
            start = escape(install.4),
            empty = escape(install.5),
            unsupported = escape(install.6),
            installing = escape(install.7),
            done = escape(install.8),
            failed = escape(install.9),
        );
    }
    let wifi = if de {
        (
            "WLAN",
            "Netzwerke suchen",
            "Verbinde das Gerät mit einem WLAN oder behalte das Kabelnetzwerk.",
            "WLAN-Passwort",
            "Verbinden",
            "Trennen",
            "Offen",
            "Keine WLAN-Netzwerke gefunden.",
            "Kein WLAN gefunden. Du kannst trotzdem fortfahren.",
            "Verbinde …",
            "Suche Netzwerke …",
            "Verbunden. Die neue Adresse erscheint nach dem Wechsel.",
            "Verbindung fehlgeschlagen. Prüfe das Passwort.",
            "Der Verbindungsversuch ist abgelaufen.",
        )
    } else {
        (
            "Wi-Fi",
            "Scan for networks",
            "Connect the device to a Wi-Fi network or keep the cable.",
            "Wi-Fi password",
            "Connect",
            "Disconnect",
            "Open",
            "No Wi-Fi networks found.",
            "No Wi-Fi hardware found. You can continue anyway.",
            "Connecting …",
            "Scanning for networks …",
            "Connected. The new address appears after the switch.",
            "Connection failed. Check the password.",
            "The connection attempt timed out.",
        )
    };
    let wifi_block = format!(
        r#"<div class="setup-wifi" data-setup-wifi data-msg-open="{open}" data-msg-connecting="{connecting}" data-msg-connected="{connected}" data-msg-failed="{failed}" data-msg-timeout="{timeout}" data-msg-empty="{empty}" data-msg-unavailable="{unavailable}" data-msg-password="{password}" data-msg-hint="{hint}" data-msg-scanning="{scanning}"><div class="setup-wifi-head"><strong>{title}</strong><button type="button" class="btn btn--secondary btn--small" data-wifi-scan>{scan}</button></div><p class="setup-wifi-status" data-wifi-status aria-live="polite">{hint}</p><ul class="setup-wifi-list" data-wifi-list hidden></ul><div class="setup-wifi-connect" data-wifi-connect hidden><label class="setup-field"><span class="login-field-label" data-wifi-pass-label>{password}</span><input class="rumahl-input" type="password" data-wifi-passphrase autocomplete="current-password" maxlength="63"></label><div class="setup-wifi-actions"><button type="button" class="btn btn--primary btn--small" data-wifi-submit>{join}</button><button type="button" class="btn btn--secondary btn--small" data-wifi-cancel>{cancel}</button></div></div><p class="setup-field-error" data-wifi-error hidden role="alert"></p></div>"#,
        title = escape(wifi.0),
        scan = escape(wifi.1),
        hint = escape(wifi.2),
        password = escape(wifi.3),
        join = escape(wifi.4),
        cancel = escape(wifi.5),
        open = escape(wifi.6),
        empty = escape(wifi.7),
        unavailable = escape(wifi.8),
        connecting = escape(wifi.9),
        scanning = escape(wifi.10),
        connected = escape(wifi.11),
        failed = escape(wifi.12),
        timeout = escape(wifi.13),
    );
    format!(
        r#"<div class="setup-screen"><section class="setup-window" aria-labelledby="setup-heading"><header class="setup-titlebar"><span class="setup-mark" aria-hidden="true">r</span><span class="setup-title">rumahl OS</span><span class="setup-badge">{badge}</span></header><div class="setup-body" data-setup-step="{step}"><ol class="setup-progress">{progress}</ol>{summary}<form method="post" action="/setup" data-login-form class="setup-form" data-setup-form data-step="{step}" data-msg-username="{msg_username}" data-msg-password="{msg_password}" data-msg-confirm="{msg_confirm}" data-msg-hostname="{msg_hostname}" data-msg-weak="{weak}" data-msg-okay="{okay}" data-msg-strong="{strong}" data-msg-show="{show}" data-msg-hide="{hide}"><section class="setup-panel{current1}" data-step-panel="1"><span class="setup-hero" aria-hidden="true">r</span><h1 id="setup-heading">{welcome_title}</h1><p class="setup-lead">{welcome_lead}</p><p class="setup-note">{welcome_note}</p>{install_block}</section><section class="setup-panel{current2}" data-step-panel="2"><h1>{account_title}</h1><p class="setup-lead">{account_lead}</p><div class="setup-grid"><label class="setup-field"><span class="login-field-label">{user_label}</span><input class="rumahl-input" id="setup-username" name="username" value="{username_value}" autocomplete="username" maxlength="128" required autofocus aria-describedby="setup-username-error"><small class="setup-help">{msg_username}</small>{username_error}</label><label class="setup-field"><span class="login-field-label">{display_label}</span><input class="rumahl-input" id="setup-display" name="displayName" value="{display_value}" maxlength="128" placeholder="Administrator"></label><label class="setup-field"><span class="login-field-label">{password_label}</span><div class="setup-input"><input class="rumahl-input" id="setup-password" name="password" type="password" autocomplete="new-password" maxlength="1024" required aria-describedby="setup-password-error"><button type="button" class="setup-reveal" data-reveal="setup-password" aria-label="{show}" title="{show}"><svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2.5 12s3.5-6 9.5-6 9.5 6 9.5 6-3.5 6-9.5 6S2.5 12 2.5 12Z"/><circle cx="12" cy="12" r="2.6"/></svg></button></div><div class="setup-strength" data-strength hidden><span><i></i></span><small></small></div>{password_error}</label><label class="setup-field"><span class="login-field-label">{confirm_label}</span><input class="rumahl-input" id="setup-confirm" name="confirm" type="password" autocomplete="new-password" maxlength="1024" required aria-describedby="setup-confirm-error">{confirm_error}</label></div></section><section class="setup-panel{current3}" data-step-panel="3"><h1>{network_title}</h1><p class="setup-lead">{network_lead}</p><div class="setup-account-card setup-network-card"><span>{connection_label}</span><strong>{network_mode}</strong>{network_addresses}</div>{network_details}<p class="setup-note">{network_note}</p>{wifi_block}</section><section class="setup-panel{current4}" data-step-panel="4"><h1>{device_title}</h1><p class="setup-lead">{device_lead}</p>{account_summary}<label class="setup-field"><span class="login-field-label">{hostname_label}</span><input class="rumahl-input" id="setup-hostname" name="hostname" value="{hostname_value}" maxlength="63" placeholder="rumahl" aria-describedby="setup-hostname-error">{hostname_error}<small class="setup-help">{msg_hostname}</small></label></section><footer class="setup-actions"><p class="setup-hint">{hint}</p><div class="setup-buttons"><button type="button" class="btn btn--secondary setup-back" data-setup-back>{back}</button><button type="button" class="btn btn--primary setup-next" data-setup-next>{next}</button><button type="submit" class="btn btn--primary setup-submit" data-setup-create>{create}</button></div></footer></form></div></section></div>"#,
        badge = step_labels.4,
        step = step,
        progress = progress,
        summary = summary,
        msg_username = escape(messages.0),
        msg_password = escape(messages.1),
        msg_confirm = escape(messages.2),
        msg_hostname = escape(messages.3),
        weak = escape(messages.4),
        okay = escape(messages.5),
        strong = escape(messages.6),
        show = escape(messages.7),
        hide = escape(messages.8),
        current1 = if step == 1 { " is-current" } else { "" },
        current2 = if step == 2 { " is-current" } else { "" },
        current3 = if step == 3 { " is-current" } else { "" },
        current4 = if step == 4 { " is-current" } else { "" },
        welcome_title = if de {
            "Willkommen bei rumahl OS"
        } else {
            "Welcome to rumahl OS"
        },
        welcome_lead = if de {
            "Dieser Assistent richtet dein Gerät ein. Alles bleibt auf dem Gerät."
        } else {
            "This assistant sets up your device. Everything stays on the device."
        },
        welcome_note = if de {
            "Du erstellst das Administratorkonto, prüfst das Netzwerk, benennst das Gerät und kannst danach direkt loslegen."
        } else {
            "Create the administrator account, check the network, name the device and start using it right away."
        },
        account_title = if de {
            "Administratorkonto"
        } else {
            "Administrator account"
        },
        account_lead = if de {
            "Dieses Konto besitzt das Gerät und kann Apps, Updates und weitere Konten verwalten."
        } else {
            "This account owns the device and manages apps, updates and other accounts."
        },
        network_title = if de { "Netzwerk" } else { "Network" },
        network_lead = if de {
            "Das Gerät bezieht seine Adresse automatisch. Du kannst es direkt nach der Einrichtung im Browser öffnen."
        } else {
            "The device obtains its address automatically. Open it in a browser as soon as setup is complete."
        },
        connection_label = if de { "Verbindung" } else { "Connection" },
        device_title = if de {
            "Gerät benennen"
        } else {
            "Name this device"
        },
        device_lead = if de {
            "Der Name erscheint im lokalen Netzwerk und auf dem Anmeldebildschirm."
        } else {
            "The name appears on the local network and on the login screen."
        },
        user_label = if de {
            "Admin-Benutzername"
        } else {
            "Admin username"
        },
        display_label = if de { "Anzeigename" } else { "Display name" },
        password_label = if de {
            "Passwort (mind. 6 Zeichen)"
        } else {
            "Password (min. 6 characters)"
        },
        confirm_label = if de {
            "Passwort wiederholen"
        } else {
            "Repeat password"
        },
        hostname_label = if de { "Gerätename" } else { "Device name" },
        wifi_block = wifi_block,
        install_block = install_block,
        next = step_labels.1,
        back = step_labels.2,
        create = step_labels.3,
        hint = step_labels.5,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_page(
    headers: &HeaderMap,
    logout: bool,
    invalid: bool,
    next: &str,
    accounts: &[LoginAccount],
    selected: Option<&str>,
    addresses: &[String],
    setup: Option<&SetupView<'_>>,
    setup_done: bool,
) -> Response {
    let de = headers
        .get("accept-language")
        .and_then(|h| h.to_str().ok())
        .is_some_and(|v| v.starts_with("de"));
    let (lang, signin, signout, choose, other, user, password, recovery, invalid_text) = if de {
        (
            "de",
            "Anmelden",
            "Abmelden",
            "Wer meldet sich an?",
            "Anderer Benutzer",
            "Benutzername",
            "Passwort",
            "Wiederherstellung",
            "Benutzername oder Passwort ist nicht korrekt. Bitte versuche es erneut.",
        )
    } else {
        (
            "en",
            "Sign in",
            "Sign out",
            "Who’s signing in?",
            "Other user",
            "Username",
            "Password",
            "Recovery",
            "The username or password is incorrect. Please try again.",
        )
    };
    let switch_user = if de {
        "Benutzer wechseln"
    } else {
        "Switch user"
    };
    let previous = if de {
        "Vorheriger Benutzer"
    } else {
        "Previous user"
    };
    let following = if de {
        "Nächster Benutzer"
    } else {
        "Next user"
    };
    let title = if logout { signout } else { signin };
    let query = |username: Option<&str>| {
        let mut serializer = url::form_urlencoded::Serializer::new(String::new());
        serializer.append_pair("next", next);
        if let Some(username) = username {
            serializer.append_pair("user", username);
        }
        escape(&format!("/login?{}", serializer.finish()))
    };
    let content = if let Some(view) = setup {
        setup_page_content(view, de)
    } else if !logout && selected.is_none() && !accounts.is_empty() {
        let tiles = accounts.iter().map(|account| {
            let name = escape(&account.display_name);
            let initial = escape(&account.display_name.chars().next().unwrap_or('?').to_uppercase().to_string());
            let href = query(Some(&account.username));
            format!(r#"<a class="account" href="{href}"><span class="rumahl-avatar rumahl-avatar--lg" data-material="theme" aria-hidden="true"><span>{initial}</span></span><span>{name}</span><small>@{username}</small></a>"#, username = escape(&account.username))
        }).collect::<String>();
        format!(
            r#"<h1 class="visually-hidden">{choose}</h1><div class="account-slider"><nav id="login-accounts" class="accounts" aria-label="{choose}">{tiles}</nav><div class="slider-controls" hidden><button type="button" class="btn btn--secondary slider-step" data-step="-1" aria-label="{previous}" aria-controls="login-accounts"><svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="m15 6-6 6 6 6" /></svg></button><span class="slider-position" aria-hidden="true"></span><button type="button" class="btn btn--secondary slider-step" data-step="1" aria-label="{following}" aria-controls="login-accounts"><svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="m9 6 6 6-6 6" /></svg></button></div></div><a class="btn btn--secondary login-action" href="{other_url}">{other}</a>"#,
            other_url = query(Some(""))
        )
    } else {
        let username = selected.unwrap_or("");
        let account = accounts.iter().find(|account| account.username == username);
        let name = account.map_or(username, |account| account.display_name.as_str());
        let heading = if logout {
            signout
        } else if name.is_empty() {
            other
        } else {
            name
        };
        let initial = if name.is_empty() {
            "◎".to_owned()
        } else {
            name.chars().next().unwrap().to_uppercase().to_string()
        };
        let fields = if logout {
            String::new()
        } else {
            let username_field = if username.is_empty() || invalid {
                format!(
                    r#"<label><span class="login-field-label">{user}</span><input class="rumahl-input" name="username" value="{}" autocomplete="username" maxlength="128" required {}></label>"#,
                    escape(username),
                    if username.is_empty() { "autofocus" } else { "" }
                )
            } else {
                format!(
                    r#"<input type="hidden" name="username" value="{}">"#,
                    escape(username)
                )
            };
            format!(
                r#"{username_field}<div class="password-row"><label><span class="login-field-label">{password}</span><input class="rumahl-input" name="password" type="password" autocomplete="current-password" maxlength="1024" required {}></label><button class="btn btn--primary" type="submit" aria-label="{signin}" title="{signin}"><svg aria-hidden="true" focusable="false" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="m9 6 6 6-6 6" /></svg></button></div><p class="login-status" role="status"></p>"#,
                if username.is_empty() { "" } else { "autofocus" }
            )
        };
        let submit = if logout {
            format!(r#"<button class="btn btn--primary" type="submit">{signout}</button>"#)
        } else {
            String::new()
        };
        let error = if invalid {
            format!(r#"<p class="error" role="alert">{invalid_text}</p>"#)
        } else {
            String::new()
        };
        let back = if logout {
            String::new()
        } else {
            format!(
                r#"<a class="btn btn--secondary login-action" href="{}"><svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="m15 6-6 6 6 6" /></svg>{switch_user}</a>"#,
                query(None)
            )
        };
        format!(
            r#"<div class="rumahl-avatar rumahl-avatar--lg selected-avatar" data-material="theme" aria-hidden="true"><span>{initial}</span></div><h1>{heading}</h1>{error}<form method="post" action="{action}" data-login-form><input type="hidden" name="next" value="{next}">{fields}{submit}</form>{back}"#,
            initial = escape(&initial),
            heading = escape(heading),
            action = if logout { "/logout" } else { "/login" },
            next = escape(next)
        )
    };
    let tokens = rumahl_ui_contracts::ResolvedTheme::stock().compile_css();
    // Never point at the shell re-export shims: they only contain an `@import`
    // a browser cannot resolve. The real stylesheets live in `@rumahl/ui`.
    let materials = include_str!("../../frontend/packages/shell/src/shell/materials.css");
    let controls = include_str!("../../frontend/packages/ui/src/components/controls.css");
    let css = include_str!("login.css");
    let address_heading = if de {
        "Gerät erreichbar unter"
    } else {
        "Device addresses"
    };
    let addresses_block = if addresses.is_empty() {
        String::new()
    } else {
        let items = addresses
            .iter()
            .map(|address| format!("<li><code>{}</code></li>", escape(address)))
            .collect::<String>();
        format!(
            r#"<section class="login-addresses" aria-label="{address_heading}"><h2>{address_heading}</h2><ul>{items}</ul></section>"#
        )
    };
    let addresses_css = ".login-addresses{margin-top:1.5rem;font-size:.85rem;opacity:.8}.login-addresses h2{font-size:.8rem;font-weight:600;margin:0 0 .35rem}.login-addresses ul{list-style:none;padding:0;margin:0;display:flex;flex-wrap:wrap;gap:.35rem .9rem}.login-addresses code{font-size:.8rem}";
    let setup_page = setup.is_some();
    let body_attr = if setup_page {
        " data-setup=\"true\""
    } else {
        ""
    };
    let profiles_class = if setup_page {
        "login-profiles setup-profiles"
    } else {
        "login-profiles"
    };
    let setup_notice = if setup_done && !setup_page {
        format!(
            r#"<p class="setup-success" role="status">{}</p>"#,
            if de {
                "Das Gerät ist eingerichtet. Melde dich mit deinem neuen Konto an."
            } else {
                "The device is ready. Sign in with your new account."
            }
        )
    } else {
        String::new()
    };
    let html = format!(
        r#"<!doctype html><html lang="{lang}" class="shell" data-theme="com.rumahl.default" data-scheme="light"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{title} · rumahl OS</title><link rel="icon" href="/icon.svg" type="image/svg+xml"><link rel="icon" href="/icon-512.png" type="image/png" sizes="512x512"><style>{tokens}{materials}{controls}{css}{addresses_css}</style><script src="/login/appearance.js"></script><script src="/login/setup.js" defer></script><script src="/os-client.js" defer></script></head><body{body_attr}><header class="lock-clock" aria-hidden="true"><span id="login-date"></span><time id="login-time"></time></header><main><section class="{profiles_class}" aria-label="{title}">{setup_notice}{content}</section>{addresses_block}</main><footer><span class="brand">rumahl <span>OS</span></span><a href="/recovery">{recovery}</a></footer></body></html>"#
    );
    let mut response = Response::new(Body::from(html));
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    response.headers_mut().insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; script-src 'self'; worker-src 'self'; connect-src 'self'; img-src 'self'; style-src 'unsafe-inline'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"));
    secure_headers(&mut response);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn html(response: Response) -> String {
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn empty_device_renders_the_browser_setup_form() {
        let errors = [SetupFieldError {
            field: "password",
            message: "The password must be at least 6 characters long.",
        }];
        let view = SetupView {
            step: 2,
            errors: &errors,
            username: "admin",
            display_name: "Administrator",
            hostname: "rumahl",
            network: crate::network_status::NetworkSummary {
                addresses: vec!["192.168.1.20".to_owned()],
                gateway: Some("192.168.1.1".to_owned()),
                dns: vec!["1.1.1.1".to_owned()],
                mode: crate::network_status::NetworkMode::Automatic,
            },
        };
        let body = html(render_page(
            &HeaderMap::new(),
            false,
            false,
            "/",
            &[],
            None,
            &[],
            Some(&view),
            false,
        ))
        .await;
        assert!(body.contains("Welcome to rumahl OS"));
        assert!(body.contains("action=\"/setup\""));
        assert!(body.contains("class=\"setup-window\""));
        assert!(body.contains("name=\"confirm\""));
        // Entered values survive an error, the password never does.
        assert!(body.contains("name=\"username\" value=\"admin\""));
        assert!(body.contains("name=\"hostname\" value=\"rumahl\""));
        assert!(body.contains("The password must be at least 6 characters long."));
        assert!(body.contains("setup-field-error"));
        assert!(body.contains("data-setup-step=\"2\""));
        // Four steps, with the live network between account and device name.
        assert!(body.contains("data-step-panel=\"3\""));
        assert!(body.contains("data-step-panel=\"4\""));
        assert!(body.contains("Network"));
        assert!(body.contains("192.168.1.20"));
        assert!(body.contains("Automatic (DHCP)"));
    }

    #[tokio::test]
    async fn account_picker_escapes_profiles_and_preserves_destination() {
        let accounts = vec![LoginAccount {
            username: "alice".into(),
            display_name: "<Alice & Bob>".into(),
        }];
        let body = html(render_page(
            &HeaderMap::new(),
            false,
            false,
            "/app/notes",
            &accounts,
            None,
            &["https://rumahl.local".to_owned()],
            None,
            false,
        ))
        .await;
        assert!(body.contains("&lt;Alice &amp; Bob&gt;"));
        assert!(!body.contains("<Alice & Bob>"));
        assert!(body.contains("next=%2Fapp%2Fnotes&amp;user=alice"));
        assert!(body.contains("Other user"));
        assert!(body.contains("https://rumahl.local"));
        assert!(!body.contains("name=\"password\""));
    }

    #[tokio::test]
    async fn selected_account_and_failed_login_keep_username_but_never_password() {
        for invalid in [false, true] {
            let body = html(render_page(
                &HeaderMap::new(),
                false,
                invalid,
                "/app/notes",
                &[],
                Some("alice"),
                &["https://rumahl.local".to_owned()],
                None,
                false,
            ))
            .await;
            assert!(body.contains("name=\"username\" value=\"alice\""));
            assert!(body.contains("name=\"password\" type=\"password\""));
            assert!(body.contains(r#"<span class="login-field-label">Password</span>"#));
            assert!(!body.contains("placeholder=\"Password\""));
            assert!(body.contains("name=\"next\" value=\"/app/notes\""));
            assert_eq!(body.contains("<p class=\"error\" role=\"alert\""), invalid);
        }
    }

    #[tokio::test]
    async fn login_uses_shell_tokens_and_shared_controls_before_paint() {
        let response = page(&HeaderMap::new(), false, false, &[]);
        let policy = response.headers()[CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap();
        assert!(policy.contains("script-src 'self'"));
        assert!(policy.contains("connect-src 'self'"));
        assert!(!policy.contains("script-src 'unsafe-inline'"));
        let body = html(response).await;
        assert!(body.contains("--rumahl-ui-color-accent:"));
        assert!(body.contains("class=\"rumahl-input\""));
        assert!(body.contains("class=\"btn btn--primary\""));
        assert!(body.contains("data-theme=\"com.rumahl.default\""));
        assert!(body.find("/login/appearance.js").unwrap() < body.find("</head>").unwrap());
        let script = login_appearance().await;
        assert_eq!(
            script.headers()[CONTENT_TYPE],
            "text/javascript; charset=utf-8"
        );
    }

    #[test]
    fn return_targets_cannot_escape_shell_or_bypass_reserved_routes() {
        for target in [
            "/",
            "/app/test/documents?mode=launcher",
            "/settings/display",
        ] {
            assert!(valid_shell_target(target));
        }
        for target in [
            "//evil.test",
            "https://evil.test",
            "/\\evil.test",
            "/api/private",
            "/x/../api/private",
            "/%61pi/private",
            "/login",
            "/assets/missing.js",
            "/.well-known/openid-configuration",
            "/x\n",
        ] {
            assert!(!valid_shell_target(target), "{target}");
        }
        let response = login_redirect_to("/app/test?mode=launcher");
        assert_eq!(
            response.headers()["location"],
            "/login?next=%2Fapp%2Ftest%3Fmode%3Dlauncher"
        );
    }

    #[test]
    fn auth_forms_preserve_same_origin_for_csrf_validation() {
        for logout in [false, true] {
            let response = page(&HeaderMap::new(), logout, false, &[]);
            assert_eq!(response.headers()["referrer-policy"], "same-origin");
            assert_eq!(response.headers()["cache-control"], "private, no-store");
        }
    }
}
