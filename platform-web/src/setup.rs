//! First-run web setup.
//!
//! A freshly flashed device boots without accounts and opens this page instead
//! of the sign-in screen. The setup service implemented by the composition
//! root provisions the administrator account, the device name and the
//! independent Recovery Environment password, marks the device as provisioned
//! and schedules a restart. Secrets are submitted in request bodies only and
//! never appear in URLs, logs or rendered error pages.

use crate::server::{GatewayState, error, record_audit, secure_headers};
use axum::{
    Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Query, State},
    http::{
        HeaderMap, HeaderValue, StatusCode,
        header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE, LOCATION},
    },
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::Arc;

const DEFAULT_DEVICE_NAME: &str = "rumahl";
const PASSWORD_MIN_CHARS: usize = 15;
const RECOVERY_PASSWORD_MIN_CHARS: usize = 15;

/// Accessibility preferences chosen during first-run setup. The shell reads
/// the matching browser preferences after sign-in, while the platform stores
/// the device-scoped choices for later sessions.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct SetupAccessibility {
    #[serde(default = "default_text_scale")]
    pub text_scale: u16,
    pub strong_text: bool,
    pub strong_focus: bool,
    pub underline_links: bool,
    pub reduce_motion: bool,
    pub reduce_transparency: bool,
}

fn default_text_scale() -> u16 {
    100
}

impl Default for SetupAccessibility {
    fn default() -> Self {
        Self {
            text_scale: default_text_scale(),
            strong_text: false,
            strong_focus: false,
            underline_links: false,
            reduce_motion: false,
            reduce_transparency: false,
        }
    }
}

/// Input submitted by the setup form. Password fields are only ever transported
/// in a same-origin request body and are dropped as soon as provisioning ends.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetupRequest {
    pub username: String,
    pub display_name: String,
    pub hostname: String,
    pub password: String,
    pub password_confirmation: String,
    pub recovery_password: String,
    pub recovery_password_confirmation: String,
    #[serde(default)]
    pub locale: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub keyboard: Option<String>,
    #[serde(default)]
    pub accessibility: Option<SetupAccessibility>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupOutcome {
    pub hostname: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupError {
    AlreadyCompleted,
    Invalid {
        field: &'static str,
        code: &'static str,
    },
    Unavailable,
}

impl SetupError {
    pub fn invalid(field: &'static str, code: &'static str) -> Self {
        Self::Invalid { field, code }
    }
}

/// Persists the first account, device identity and recovery verifier.
///
/// Implementations must recheck the unprovisioned state before mutating,
/// reject malformed input and never return or log plaintext passwords.
pub trait DeviceSetup: Send + Sync + 'static {
    fn required(&self) -> Result<bool, SetupError>;
    fn complete(&self, request: SetupRequest) -> Result<SetupOutcome, SetupError>;
}

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new()
        .route("/setup", get(setup_page).post(setup_form))
        .route("/setup/done", get(setup_done))
        .route("/setup/setup.js", get(setup_script))
        .route("/device-ca.pem", get(device_ca))
        .route("/api/v1/setup/status", get(setup_status))
        .route("/api/v1/setup/complete", post(setup_complete))
        .route("/api/v1/setup/restart", post(setup_restart))
        .layer(DefaultBodyLimit::max(8192))
}

/// True while the device still needs its initial setup. A missing or failing
/// setup service never locks an existing installation out of sign-in.
pub(crate) async fn is_required(state: &Arc<GatewayState>) -> bool {
    let Some(setup) = state.device_setup.clone() else {
        return false;
    };
    matches!(
        tokio::task::spawn_blocking(move || setup.required()).await,
        Ok(Ok(true))
    )
}

pub(crate) fn redirect_to_setup() -> Response {
    redirect("/setup")
}

fn redirect(location: &'static str) -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::SEE_OTHER;
    response
        .headers_mut()
        .insert(LOCATION, HeaderValue::from_static(location));
    secure_headers(&mut response);
    response
}

fn json_error(status: StatusCode, code: &str, field: Option<&str>) -> Response {
    let mut value = serde_json::json!({ "error": code });
    if let Some(field) = field
        && let Some(object) = value.as_object_mut()
    {
        object.insert("field".to_owned(), serde_json::json!(field));
    }
    let mut response = (status, axum::Json(value)).into_response();
    secure_headers(&mut response);
    response
}

async fn setup_script() -> Response {
    let mut response = (
        [(CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("setup.js"),
    )
        .into_response();
    response.headers_mut().insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; base-uri 'none'"),
    );
    secure_headers(&mut response);
    response
}

fn device_ca_path() -> PathBuf {
    std::env::var_os("RUMAHL_DEVICE_CA_FILE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/var/lib/rumahl-ca/ca.pem"))
}

async fn device_ca() -> Response {
    let path = device_ca_path();
    let Ok(metadata) = std::fs::symlink_metadata(&path) else {
        return error(StatusCode::NOT_FOUND);
    };
    if !metadata.file_type().is_file() || metadata.len() > 64 * 1024 {
        return error(StatusCode::NOT_FOUND);
    }
    let Ok(bytes) = std::fs::read(&path) else {
        return error(StatusCode::NOT_FOUND);
    };
    if !bytes.starts_with(b"-----BEGIN CERTIFICATE-----") {
        return error(StatusCode::NOT_FOUND);
    }
    let mut response = Response::new(Body::from(bytes));
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/x-pem-file"),
    );
    response.headers_mut().insert(
        "content-disposition",
        HeaderValue::from_static("attachment; filename=\"rumahl-device-ca.pem\""),
    );
    secure_headers(&mut response);
    response
}

async fn setup_status(State(state): State<Arc<GatewayState>>) -> Response {
    let Some(setup) = state.device_setup.clone() else {
        let mut response = axum::Json(serde_json::json!({
            "setupRequired": false,
            "defaultHostname": DEFAULT_DEVICE_NAME,
        }))
        .into_response();
        secure_headers(&mut response);
        return response;
    };
    let required = match tokio::task::spawn_blocking(move || setup.required()).await {
        Ok(Ok(required)) => required,
        _ => {
            return json_error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", None);
        }
    };
    let mut response = axum::Json(serde_json::json!({
        "setupRequired": required,
        "defaultHostname": DEFAULT_DEVICE_NAME,
        "passwordMinLength": PASSWORD_MIN_CHARS,
        "recoveryPasswordMinLength": RECOVERY_PASSWORD_MIN_CHARS,
    }))
    .into_response();
    secure_headers(&mut response);
    response
}

async fn setup_page(State(state): State<Arc<GatewayState>>, headers: HeaderMap) -> Response {
    if state.device_setup.is_none() {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    }
    if !is_required(&state).await {
        return redirect("/login");
    }
    let de = prefers_german(&headers);
    let locale = form_locale(de, None);
    let country = default_country_for(&locale).to_owned();
    let timezone = default_timezone_for(&country).to_owned();
    let keyboard = default_keyboard_for(&locale).to_owned();
    setup_page_response(
        de,
        None,
        &FormValues {
            username: String::new(),
            display_name: String::new(),
            hostname: DEFAULT_DEVICE_NAME.to_owned(),
            locale,
            country,
            timezone,
            keyboard,
            accessibility: SetupAccessibility::default(),
        },
        StatusCode::OK,
    )
}

async fn setup_done(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<std::collections::BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if is_required(&state).await {
        return redirect("/setup");
    }
    // Keep the completion screen in the language chosen during setup even when
    // the browser originally requested another language.
    let stored_de = state
        .state_dir
        .as_ref()
        .and_then(|directory| {
            std::fs::read_to_string(directory.join("device-preferences.json")).ok()
        })
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| {
            value
                .get("language")
                .and_then(serde_json::Value::as_str)
                .map(|value| value == "de")
        });
    let de = stored_de.unwrap_or_else(|| prefers_german(&headers));
    let manual = query.get("manual").is_some_and(|value| value == "1");
    render_done_page(de, manual)
}

fn prefers_german(headers: &HeaderMap) -> bool {
    headers
        .get("accept-language")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.trim_start().to_ascii_lowercase().starts_with("de"))
}

fn form_locale(de: bool, requested: Option<&str>) -> String {
    match requested {
        Some("de-DE" | "de") => "de-DE".to_owned(),
        Some("en-US" | "en") => "en-US".to_owned(),
        _ if de => "de-DE".to_owned(),
        _ => "en-US".to_owned(),
    }
}

fn default_country_for(locale: &str) -> &'static str {
    if locale.starts_with("de") { "DE" } else { "US" }
}

fn default_timezone_for(country: &str) -> &'static str {
    match country {
        "DE" => "Europe/Berlin",
        "AT" => "Europe/Vienna",
        "CH" => "Europe/Zurich",
        "US" => "America/New_York",
        "CA" => "America/Toronto",
        "GB" => "Europe/London",
        "IE" => "Europe/Dublin",
        "FR" => "Europe/Paris",
        "NL" => "Europe/Amsterdam",
        "BE" => "Europe/Brussels",
        "ES" => "Europe/Madrid",
        "PT" => "Europe/Lisbon",
        "IT" => "Europe/Rome",
        "PL" => "Europe/Warsaw",
        "CZ" => "Europe/Prague",
        "SE" => "Europe/Stockholm",
        "NO" => "Europe/Oslo",
        "DK" => "Europe/Copenhagen",
        "FI" => "Europe/Helsinki",
        "TR" => "Europe/Istanbul",
        "AU" => "Australia/Sydney",
        "NZ" => "Pacific/Auckland",
        "JP" => "Asia/Tokyo",
        "KR" => "Asia/Seoul",
        "CN" => "Asia/Shanghai",
        "IN" => "Asia/Kolkata",
        "SG" => "Asia/Singapore",
        "AE" => "Asia/Dubai",
        "BR" => "America/Sao_Paulo",
        "MX" => "America/Mexico_City",
        "ZA" => "Africa/Johannesburg",
        _ => "UTC",
    }
}

fn default_keyboard_for(locale: &str) -> &'static str {
    if locale.starts_with("de") { "de" } else { "us" }
}

#[derive(Debug, Clone)]
struct FormValues {
    username: String,
    display_name: String,
    hostname: String,
    locale: String,
    country: String,
    timezone: String,
    keyboard: String,
    accessibility: SetupAccessibility,
}

async fn setup_complete(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return json_error(StatusCode::FORBIDDEN, "forbidden", None);
    }
    if content_type(&headers).as_deref() != Some("application/json") {
        return json_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported-media-type",
            None,
        );
    }
    let Ok(mut request) = serde_json::from_slice::<SetupRequest>(&body) else {
        return json_error(StatusCode::BAD_REQUEST, "invalid-request", None);
    };
    request.locale = Some(form_locale(
        prefers_german(&headers),
        request.locale.as_deref(),
    ));
    match complete_inner(&state, request).await {
        Ok((_, restarting)) => {
            let mut response = axum::Json(serde_json::json!({
                "ok": true,
                "restarting": restarting,
            }))
            .into_response();
            secure_headers(&mut response);
            response
        }
        Err(failure) => json_error(failure.status, failure.code, failure.field),
    }
}

async fn setup_form(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let de = prefers_german(&headers);
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    if content_type(&headers).as_deref() != Some("application/x-www-form-urlencoded") {
        return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let fallback_locale = form_locale(de, None);
    let fallback_country = default_country_for(&fallback_locale).to_owned();
    let fallback_timezone = default_timezone_for(&fallback_country).to_owned();
    let fallback_keyboard = default_keyboard_for(&fallback_locale).to_owned();
    let Some(fields) = parse_form(&body) else {
        return setup_page_response(
            de,
            Some("invalid-request"),
            &FormValues {
                username: String::new(),
                display_name: String::new(),
                hostname: DEFAULT_DEVICE_NAME.to_owned(),
                locale: fallback_locale,
                country: fallback_country,
                timezone: fallback_timezone,
                keyboard: fallback_keyboard,
                accessibility: SetupAccessibility::default(),
            },
            StatusCode::BAD_REQUEST,
        );
    };
    let username = fields.get("username").cloned().unwrap_or_default();
    let display_name = fields.get("displayName").cloned().unwrap_or_default();
    let hostname = fields.get("hostname").cloned().unwrap_or_default();
    let locale = form_locale(de, fields.get("locale").map(String::as_str));
    let country = fields
        .get("country")
        .filter(|value| !value.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| default_country_for(&locale).to_owned());
    let timezone = fields
        .get("timezone")
        .filter(|value| !value.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| default_timezone_for(&country).to_owned());
    let keyboard = fields
        .get("keyboard")
        .filter(|value| !value.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| default_keyboard_for(&locale).to_owned());
    let flag = |name: &str| {
        fields
            .get(name)
            .is_some_and(|value| matches!(value.as_str(), "1" | "on" | "true"))
    };
    let accessibility = SetupAccessibility {
        text_scale: fields
            .get("textScale")
            .and_then(|value| value.parse::<u16>().ok())
            .unwrap_or(100),
        strong_text: flag("strongText"),
        strong_focus: flag("strongFocus"),
        underline_links: flag("underlineLinks"),
        reduce_motion: flag("reduceMotion"),
        reduce_transparency: flag("reduceTransparency"),
    };
    // Preserve only non-secret fields for a server-rendered retry.
    let values = FormValues {
        username: username.clone(),
        display_name: display_name.clone(),
        hostname: hostname.clone(),
        locale: locale.clone(),
        country: country.clone(),
        timezone: timezone.clone(),
        keyboard: keyboard.clone(),
        accessibility: accessibility.clone(),
    };
    let request = SetupRequest {
        username,
        display_name,
        hostname,
        password: fields.get("password").cloned().unwrap_or_default(),
        password_confirmation: fields
            .get("passwordConfirmation")
            .cloned()
            .unwrap_or_default(),
        recovery_password: fields.get("recoveryPassword").cloned().unwrap_or_default(),
        recovery_password_confirmation: fields
            .get("recoveryPasswordConfirmation")
            .cloned()
            .unwrap_or_default(),
        locale: Some(locale),
        country: Some(country),
        timezone: Some(timezone),
        keyboard: Some(keyboard),
        accessibility: Some(accessibility),
    };
    match complete_inner(&state, request).await {
        Ok(_) => redirect("/setup/done"),
        Err(failure) if failure.code == "already-completed" => redirect("/login"),
        Err(failure) => setup_page_response(de, Some(failure.code), &values, failure.status),
    }
}

fn broker_ready() -> bool {
    crate::host_config::request(&serde_json::json!({ "op": "ping" }))
        .ok()
        .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}

fn schedule_restart() {
    tokio::spawn(async move {
        // Give the browser time to receive the response and show the restart
        // screen before the privileged broker restarts the device. The device
        // name is already persisted under /var and is applied at boot, so the
        // running network identity is not mutated before the restart.
        tokio::time::sleep(std::time::Duration::from_millis(1600)).await;
        let _ = tokio::task::spawn_blocking(|| {
            let _ = crate::host_config::request(&serde_json::json!({ "op": "system-reboot" }));
        })
        .await;
    });
}

async fn setup_restart(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return json_error(StatusCode::FORBIDDEN, "forbidden", None);
    }
    if content_type(&headers).as_deref() != Some("application/json") {
        return json_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported-media-type",
            None,
        );
    }
    if body.len() > 1024 {
        return json_error(StatusCode::PAYLOAD_TOO_LARGE, "request-too-large", None);
    }
    if state.device_setup.is_none() {
        return json_error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", None);
    }
    if is_required(&state).await {
        return json_error(StatusCode::CONFLICT, "setup-pending", None);
    }
    let available = tokio::task::spawn_blocking(broker_ready)
        .await
        .unwrap_or(false);
    if !available {
        return json_error(StatusCode::SERVICE_UNAVAILABLE, "restart-unavailable", None);
    }
    schedule_restart();
    let mut response = axum::Json(serde_json::json!({
        "ok": true,
        "restarting": true,
    }))
    .into_response();
    secure_headers(&mut response);
    response
}

fn parse_form(body: &[u8]) -> Option<std::collections::BTreeMap<String, String>> {
    const ALLOWED: &[&str] = &[
        "username",
        "displayName",
        "hostname",
        "password",
        "passwordConfirmation",
        "recoveryPassword",
        "recoveryPasswordConfirmation",
        "locale",
        "country",
        "timezone",
        "keyboard",
        "textScale",
        "strongText",
        "strongFocus",
        "underlineLinks",
        "reduceMotion",
        "reduceTransparency",
    ];
    let mut fields = std::collections::BTreeMap::new();
    for (key, value) in url::form_urlencoded::parse(body) {
        if !ALLOWED.contains(&key.as_ref()) || fields.contains_key(key.as_ref()) {
            return None;
        }
        fields.insert(key.into_owned(), value.into_owned());
    }
    Some(fields)
}

struct SetupFailure {
    status: StatusCode,
    code: &'static str,
    field: Option<&'static str>,
}

async fn complete_inner(
    state: &Arc<GatewayState>,
    request: SetupRequest,
) -> Result<(SetupOutcome, bool), SetupFailure> {
    let Some(setup) = state.device_setup.clone() else {
        return Err(SetupFailure {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: "unavailable",
            field: None,
        });
    };
    let result = crate::browser_auth::password_work(state, move || setup.complete(request))
        .await
        .map_err(|_| SetupFailure {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: "unavailable",
            field: None,
        })?;
    let _outcome = match result {
        Ok(outcome) => outcome,
        Err(SetupError::AlreadyCompleted) => {
            return Err(SetupFailure {
                status: StatusCode::CONFLICT,
                code: "already-completed",
                field: None,
            });
        }
        Err(SetupError::Invalid { field, code }) => {
            return Err(SetupFailure {
                status: StatusCode::BAD_REQUEST,
                code,
                field: Some(field),
            });
        }
        Err(SetupError::Unavailable) => {
            return Err(SetupFailure {
                status: StatusCode::SERVICE_UNAVAILABLE,
                code: "unavailable",
                field: None,
            });
        }
    };
    record_audit(
        state,
        rumahl_core::AuditActor::Os,
        rumahl_core::AuditAction::Maintenance,
        rumahl_core::AuditOutcome::Success,
        Some("device setup completed"),
    );
    // Setup must not reboot the device on its own. The account, hostname and
    // login files are already usable; the administrator explicitly triggers a
    // restart from the completion screen if desired.
    let _ = broker_ready;
    Ok((_outcome, false))
}

fn content_type(headers: &HeaderMap) -> Option<String> {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| {
            value
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
        })
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\'', "&#39;")
}

fn error_text(de: bool, code: &str) -> &'static str {
    match (de, code) {
        (true, "invalid-username") => {
            "Dieser Benutzername ist nicht gültig. Erlaubt sind Buchstaben, Zahlen, Punkte, Bindestriche und Unterstriche."
        }
        (false, "invalid-username") => {
            "This username is not valid. Use letters, numbers, dots, hyphens and underscores."
        }
        (true, "invalid-display-name") => {
            "Bitte gib einen Anzeigenamen mit höchstens 128 Zeichen ein."
        }
        (false, "invalid-display-name") => "Enter a display name with at most 128 characters.",
        (true, "invalid-hostname") => {
            "Bitte gib einen Gerätenamen mit bis zu 63 Zeichen ein (Buchstaben, Zahlen und Bindestriche)."
        }
        (false, "invalid-hostname") => {
            "Enter a device name with up to 63 characters (letters, numbers and hyphens)."
        }
        (true, "password-too-short") => "Das Passwort muss mindestens 15 Zeichen lang sein.",
        (false, "password-too-short") => "The password must contain at least 15 characters.",
        (true, "password-too-long") => "Das Passwort ist zu lang.",
        (false, "password-too-long") => "The password is too long.",
        (true, "password-blocked" | "password-invalid") => {
            "Dieses Passwort kann nicht verwendet werden. Bitte wähle ein anderes."
        }
        (false, "password-blocked" | "password-invalid") => {
            "This password cannot be used. Please choose another one."
        }
        (true, "password-mismatch") => "Die beiden Passwörter stimmen nicht überein.",
        (false, "password-mismatch") => "The two passwords do not match.",
        (true, "recovery-password-too-short") => {
            "Das Wiederherstellungspasswort muss mindestens 15 Zeichen lang sein."
        }
        (false, "recovery-password-too-short") => {
            "The recovery password must contain at least 15 characters."
        }
        (true, "recovery-password-mismatch") => {
            "Die beiden Wiederherstellungspasswörter stimmen nicht überein."
        }
        (false, "recovery-password-mismatch") => "The two recovery passwords do not match.",
        (true, "recovery-password-invalid") => {
            "Dieses Wiederherstellungspasswort kann nicht verwendet werden. Bitte wähle ein anderes."
        }
        (false, "recovery-password-invalid") => {
            "This recovery password cannot be used. Please choose another one."
        }
        (true, "invalid-country") => "Bitte wähle ein gültiges Land aus.",
        (false, "invalid-country") => "Please choose a valid country.",
        (true, "invalid-timezone") => "Bitte wähle eine gültige Zeitzone aus.",
        (false, "invalid-timezone") => "Please choose a valid time zone.",
        (true, "invalid-keyboard") => "Bitte wähle ein gültiges Tastaturlayout aus.",
        (false, "invalid-keyboard") => "Please choose a valid keyboard layout.",
        (true, "invalid-accessibility") => "Bitte prüfe die Barrierefreiheits-Einstellungen.",
        (false, "invalid-accessibility") => "Please check the accessibility settings.",
        (true, "already-completed") => "Dieses Gerät wurde bereits eingerichtet.",
        (false, "already-completed") => "This device has already been set up.",
        (true, _) => "Die Einrichtung konnte nicht abgeschlossen werden. Bitte versuche es erneut.",
        (false, _) => "Setup could not be completed. Please try again.",
    }
}

const COUNTRIES: &[(&str, &str, &str, &str)] = &[
    ("DE", "Germany", "Deutschland", "Europe/Berlin"),
    ("AT", "Austria", "Österreich", "Europe/Vienna"),
    ("CH", "Switzerland", "Schweiz", "Europe/Zurich"),
    ("US", "United States", "USA", "America/New_York"),
    ("CA", "Canada", "Kanada", "America/Toronto"),
    ("GB", "United Kingdom", "Großbritannien", "Europe/London"),
    ("IE", "Ireland", "Irland", "Europe/Dublin"),
    ("FR", "France", "Frankreich", "Europe/Paris"),
    ("NL", "Netherlands", "Niederlande", "Europe/Amsterdam"),
    ("BE", "Belgium", "Belgien", "Europe/Brussels"),
    ("ES", "Spain", "Spanien", "Europe/Madrid"),
    ("PT", "Portugal", "Portugal", "Europe/Lisbon"),
    ("IT", "Italy", "Italien", "Europe/Rome"),
    ("PL", "Poland", "Polen", "Europe/Warsaw"),
    ("CZ", "Czechia", "Tschechien", "Europe/Prague"),
    ("SE", "Sweden", "Schweden", "Europe/Stockholm"),
    ("NO", "Norway", "Norwegen", "Europe/Oslo"),
    ("DK", "Denmark", "Dänemark", "Europe/Copenhagen"),
    ("FI", "Finland", "Finnland", "Europe/Helsinki"),
    ("TR", "Türkiye", "Türkei", "Europe/Istanbul"),
    ("AU", "Australia", "Australien", "Australia/Sydney"),
    ("NZ", "New Zealand", "Neuseeland", "Pacific/Auckland"),
    ("JP", "Japan", "Japan", "Asia/Tokyo"),
    ("KR", "South Korea", "Südkorea", "Asia/Seoul"),
    ("CN", "China", "China", "Asia/Shanghai"),
    ("IN", "India", "Indien", "Asia/Kolkata"),
    ("SG", "Singapore", "Singapur", "Asia/Singapore"),
    (
        "AE",
        "United Arab Emirates",
        "Vereinigte Arabische Emirate",
        "Asia/Dubai",
    ),
    ("BR", "Brazil", "Brasilien", "America/Sao_Paulo"),
    ("MX", "Mexico", "Mexiko", "America/Mexico_City"),
    ("ZA", "South Africa", "Südafrika", "Africa/Johannesburg"),
];

const TIMEZONES: &[&str] = &[
    "UTC",
    "Europe/Berlin",
    "Europe/Vienna",
    "Europe/Zurich",
    "Europe/London",
    "Europe/Dublin",
    "Europe/Paris",
    "Europe/Amsterdam",
    "Europe/Brussels",
    "Europe/Madrid",
    "Europe/Lisbon",
    "Europe/Rome",
    "Europe/Warsaw",
    "Europe/Prague",
    "Europe/Stockholm",
    "Europe/Oslo",
    "Europe/Copenhagen",
    "Europe/Helsinki",
    "Europe/Istanbul",
    "America/New_York",
    "America/Chicago",
    "America/Denver",
    "America/Los_Angeles",
    "America/Toronto",
    "America/Vancouver",
    "America/Mexico_City",
    "America/Sao_Paulo",
    "Africa/Johannesburg",
    "Asia/Dubai",
    "Asia/Kolkata",
    "Asia/Singapore",
    "Asia/Shanghai",
    "Asia/Seoul",
    "Asia/Tokyo",
    "Australia/Sydney",
    "Pacific/Auckland",
];

const KEYBOARDS: &[(&str, &str, &str)] = &[
    ("de", "German (QWERTZ)", "Deutsch (QWERTZ)"),
    ("us", "English (US)", "Englisch (US)"),
    ("gb", "English (UK)", "Englisch (UK)"),
    ("fr", "French (AZERTY)", "Französisch (AZERTY)"),
    ("ch", "Swiss German", "Schweizerdeutsch"),
    ("es", "Spanish", "Spanisch"),
    ("it", "Italian", "Italienisch"),
    ("nl", "Dutch", "Niederländisch"),
    ("be", "Belgian", "Belgisch"),
    ("pt", "Portuguese", "Portugiesisch"),
    ("pl", "Polish", "Polnisch"),
    ("cz", "Czech", "Tschechisch"),
    ("se", "Swedish", "Schwedisch"),
    ("no", "Norwegian", "Norwegisch"),
    ("dk", "Danish", "Dänisch"),
    ("fi", "Finnish", "Finnisch"),
    ("tr", "Turkish", "Türkisch"),
];

const UI_TEXT: &[(&str, &str, &str)] = &[
    ("title", "rumahl OS einrichten", "Set up rumahl OS"),
    ("eyebrow", "Erste Einrichtung", "First-time setup"),
    (
        "splash",
        "rumahl OS wird vorbereitet …",
        "Preparing rumahl OS …",
    ),
    ("step_of", "Schritt 1 von 5", "Step 1 of 5"),
    ("step1_title", "Sprache & Region", "Language & region"),
    (
        "step1_intro",
        "Wähle Sprache, Land, Zeitzone und Tastaturlayout für dein Gerät.",
        "Choose language, country, time zone and keyboard layout for your device.",
    ),
    ("language", "Sprache", "Language"),
    ("language_de", "Deutsch", "German"),
    ("language_en", "English", "English"),
    (
        "language_de_hint",
        "Deutschland · Deutsch",
        "Germany · German",
    ),
    (
        "language_en_hint",
        "International · English",
        "International · English",
    ),
    ("country", "Land", "Country"),
    ("timezone", "Zeitzone", "Time zone"),
    ("keyboard", "Tastaturlayout", "Keyboard layout"),
    ("step2_title", "Konto & Gerät", "Account & device"),
    (
        "step2_intro",
        "Lege dein Administratorkonto und den Namen des Geräts fest.",
        "Choose your administrator account and the device name.",
    ),
    (
        "account_heading",
        "Administratorkonto",
        "Administrator account",
    ),
    ("username", "Benutzername", "Username"),
    ("display_name", "Anzeigename", "Display name"),
    ("hostname", "Gerätename", "Device name"),
    (
        "hostname_hint",
        "Name, unter dem das Gerät in deinem Netzwerk erscheint.",
        "The name this device uses on your network.",
    ),
    ("step3_title", "Sicherheit", "Security"),
    (
        "step3_intro",
        "Wähle ein starkes Passwort und ein unabhängiges Wiederherstellungspasswort.",
        "Choose a strong password and a separate recovery password.",
    ),
    ("security_heading", "Passwort", "Password"),
    ("password", "Passwort", "Password"),
    ("password_repeat", "Passwort wiederholen", "Repeat password"),
    (
        "password_hint",
        "Mindestens 15 Zeichen.",
        "At least 15 characters.",
    ),
    (
        "recovery_heading",
        "Wiederherstellungspasswort",
        "Recovery password",
    ),
    (
        "recovery_hint",
        "Mindestens 15 Zeichen. Du brauchst es nur, wenn rumahl OS nicht mehr startet.",
        "At least 15 characters. You only need it if rumahl OS cannot start.",
    ),
    (
        "recovery_repeat",
        "Wiederherstellungspasswort wiederholen",
        "Repeat recovery password",
    ),
    ("safety_heading", "Sicherheit", "Safety"),
    (
        "safety_text",
        "Das Administratorkonto und das Wiederherstellungspasswort bleiben getrennt.",
        "Your administrator account and recovery password stay separate.",
    ),
    ("step4_title", "Barrierefreiheit", "Accessibility"),
    (
        "step4_intro",
        "Passe Darstellung und Bewegung an deine Bedürfnisse an.",
        "Adjust display and motion to your needs.",
    ),
    ("text_size", "Textgröße", "Text size"),
    ("text_size_standard", "100 % · Standard", "100 % · Default"),
    ("text_size_large", "115 % · Größer", "115 % · Larger"),
    (
        "text_size_xlarge",
        "130 % · Sehr groß",
        "130 % · Extra large",
    ),
    (
        "strong_text",
        "Kräftigerer Begleittext",
        "Stronger secondary text",
    ),
    (
        "strong_text_hint",
        "Zeigt gedämpften Text in derselben Farbe wie den Haupttext.",
        "Give subdued text the same color as primary text.",
    ),
    (
        "strong_focus",
        "Deutlicherer Fokusrahmen",
        "Stronger focus outline",
    ),
    (
        "strong_focus_hint",
        "Hebt das aktive Bedienelement bei der Tastaturnavigation hervor.",
        "Make the active control easier to spot when moving with the keyboard.",
    ),
    ("underline_links", "Links unterstreichen", "Underline links"),
    (
        "underline_links_hint",
        "Macht Links auch ohne Farbunterschied erkennbar.",
        "Mark links with an underline so they are recognizable without relying on color.",
    ),
    ("reduce_motion", "Bewegung reduzieren", "Reduce motion"),
    (
        "reduce_motion_hint",
        "Reduziert Übergänge und Animationen in der Oberfläche.",
        "Limit transitions and animations throughout the shell.",
    ),
    (
        "reduce_transparency",
        "Transparenz reduzieren",
        "Reduce transparency",
    ),
    (
        "reduce_transparency_hint",
        "Verwendet deckende Flächen, damit der Hintergrund weniger durchscheint.",
        "Use solid surfaces so the wallpaper shows through less.",
    ),
    ("preview", "Vorschau", "Preview"),
    (
        "preview_sample",
        "Franz jagt im komplett verwahrlosten Taxi quer durch Bayern.",
        "The quick brown fox jumps over the lazy dog.",
    ),
    ("step5_title", "Übersicht", "Review"),
    (
        "step5_intro",
        "Prüfe deine Angaben und schließe die Einrichtung ab.",
        "Review your settings and finish setup.",
    ),
    (
        "review_note",
        "Deine Angaben werden vor dem Abschluss zusammengefasst.",
        "Your settings are summarized before finishing.",
    ),
    ("review_language", "Sprache", "Language"),
    ("review_country", "Land", "Country"),
    ("review_timezone", "Zeitzone", "Time zone"),
    ("review_keyboard", "Tastaturlayout", "Keyboard layout"),
    (
        "review_account",
        "Administratorkonto",
        "Administrator account",
    ),
    ("review_device", "Gerätename", "Device name"),
    ("review_accessibility", "Barrierefreiheit", "Accessibility"),
    ("review_security", "Sicherheit", "Security"),
    (
        "review_security_value",
        "Passwörter werden sicher verschlüsselt gespeichert.",
        "Passwords are stored securely.",
    ),
    ("review_enabled", "Aktiviert", "Enabled"),
    ("review_disabled", "Aus", "Off"),
    ("back", "Zurück", "Back"),
    ("next", "Weiter", "Next"),
    ("submit", "Gerät einrichten", "Set up device"),
    ("busy", "Einrichtung läuft …", "Setting up …"),
    (
        "certificate",
        "Gerätezertifikat herunterladen",
        "Download device certificate",
    ),
    (
        "window_brand_label",
        "rumahl OS Einrichtungsfenster",
        "rumahl OS setup window",
    ),
];

fn country_options(de: bool, selected: &str) -> String {
    COUNTRIES
        .iter()
        .map(|(code, en, german, timezone)| {
            let label = if de { *german } else { *en };
            let selected_attr = if *code == selected { " selected" } else { "" };
            format!(
                r#"<option value="{code}" data-en="{en}" data-de="{de_name}" data-timezone="{timezone}"{selected_attr}>{label}</option>"#,
                code = escape(code),
                en = escape(en),
                de_name = escape(german),
                timezone = escape(timezone),
                selected_attr = selected_attr,
                label = escape(label),
            )
        })
        .collect::<Vec<_>>()
        .join("")
}

fn timezone_options(selected: &str) -> String {
    let mut zones: Vec<&str> = TIMEZONES.to_vec();
    if !zones.contains(&selected) && !selected.is_empty() {
        zones.insert(0, selected);
    }
    zones
        .iter()
        .map(|zone| {
            let selected_attr = if *zone == selected { " selected" } else { "" };
            format!(
                r#"<option value="{zone}"{selected_attr}>{zone}</option>"#,
                zone = escape(zone),
                selected_attr = selected_attr,
            )
        })
        .collect::<Vec<_>>()
        .join("")
}

fn keyboard_options(de: bool, selected: &str) -> String {
    KEYBOARDS
        .iter()
        .map(|(code, en, german)| {
            let label = if de { *german } else { *en };
            let selected_attr = if *code == selected { " selected" } else { "" };
            format!(
                r#"<option value="{code}" data-en="{en}" data-de="{de_name}"{selected_attr}>{label}</option>"#,
                code = escape(code),
                en = escape(en),
                de_name = escape(german),
                selected_attr = selected_attr,
                label = escape(label),
            )
        })
        .collect::<Vec<_>>()
        .join("")
}

fn text_scale_options(de: bool, selected: u16) -> String {
    [
        (100, "text_size_standard"),
        (115, "text_size_large"),
        (130, "text_size_xlarge"),
    ]
    .into_iter()
    .map(|(value, key)| {
        let fallback = if value == 100 {
            if de {
                "100 % · Standard"
            } else {
                "100 % · Default"
            }
        } else if value == 115 {
            if de {
                "115 % · Größer"
            } else {
                "115 % · Larger"
            }
        } else if de {
            "130 % · Sehr groß"
        } else {
            "130 % · Extra large"
        };
        let _ = key;
        let selected_attr = if value == selected { " selected" } else { "" };
        format!(r#"<option value="{value}"{selected_attr}>{fallback}</option>"#)
    })
    .collect::<Vec<_>>()
    .join("")
}

const SETUP_TEMPLATE: &str = r#"<!doctype html><html lang="@@LANG@@" class="shell setup-document" data-theme="com.rumahl.default" data-scheme="light"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover"><title>@@title@@ · rumahl OS</title><link rel="icon" href="/icon.svg" type="image/svg+xml"><link rel="icon" href="/icon-512.png" type="image/png" sizes="512x512"><style>@@STYLES@@</style><script src="/login/appearance.js"></script><script src="/setup/setup.js" defer></script><noscript><style>.setup-splash{display:none!important}.setup-wizard{opacity:1!important;transform:none!important;animation:none!important}.setup-window{width:min(100%,840px)!important;animation:none!important}[data-setup-nav]{display:none!important}.setup-step[hidden]{display:block!important}</style></noscript></head><body class="setup-body"><main class="setup-main"><section class="setup-window" data-setup-window aria-label="@@window_brand_label@@"><div class="setup-window-bar"><span class="setup-window-brand"><img src="/icon.svg" width="26" height="26" alt="">rumahl <span>OS</span></span><span class="setup-window-eyebrow" data-i18n="eyebrow">@@eyebrow@@</span></div><div class="setup-splash" data-setup-splash aria-hidden="true"><div class="setup-splash-mark"><span class="setup-splash-ring"></span><img class="setup-splash-logo" src="/icon.svg" alt=""></div><div class="setup-splash-copy"><strong>rumahl OS</strong><span data-i18n="splash">@@splash@@</span></div></div><div class="setup-wizard" data-setup-wizard><header class="setup-wizard-head"><div class="setup-wizard-copy"><p class="setup-step-label" data-setup-step-label>@@step_of@@</p><h1 id="setup-heading" data-setup-title data-i18n="step1_title">@@step1_title@@</h1><p class="setup-intro" data-setup-intro data-i18n="step1_intro">@@step1_intro@@</p></div><div class="setup-progress" data-setup-progress role="progressbar" aria-valuemin="1" aria-valuemax="5" aria-valuenow="1" aria-label="Fortschritt / Progress"></div></header>@@ERROR_BLOCK@@<form method="post" action="/setup" data-setup-form data-busy-label="@@busy@@" novalidate><input type="hidden" name="locale" value="@@LOCALE@@" data-setup-locale><section class="setup-step" data-step="1" data-title-key="step1_title" data-intro-key="step1_intro"><div class="setup-language-grid" role="group" aria-label="@@language@@"><button type="button" class="setup-language-option" data-setup-language="de-DE" aria-pressed="@@LANG_DE_PRESSED@@"><strong data-i18n="language_de">@@language_de@@</strong><small data-i18n="language_de_hint">@@language_de_hint@@</small></button><button type="button" class="setup-language-option" data-setup-language="en-US" aria-pressed="@@LANG_EN_PRESSED@@"><strong data-i18n="language_en">@@language_en@@</strong><small data-i18n="language_en_hint">@@language_en_hint@@</small></button></div><div class="setup-field-grid"><label class="setup-field"><span class="login-field-label" data-i18n="country">@@country@@</span><select class="rumahl-input" name="country" data-setup-country>@@COUNTRY_OPTIONS@@</select></label><label class="setup-field"><span class="login-field-label" data-i18n="timezone">@@timezone@@</span><select class="rumahl-input" name="timezone" data-setup-timezone>@@TIMEZONE_OPTIONS@@</select></label><label class="setup-field setup-field--wide"><span class="login-field-label" data-i18n="keyboard">@@keyboard@@</span><select class="rumahl-input" name="keyboard" data-setup-keyboard>@@KEYBOARD_OPTIONS@@</select></label></div></section><section class="setup-step" data-step="2" data-title-key="step2_title" data-intro-key="step2_intro"><p class="setup-section-label" data-i18n="account_heading">@@account_heading@@</p><div class="setup-field-grid"><label class="setup-field"><span class="login-field-label" data-i18n="username">@@username@@</span><input class="rumahl-input" name="username" value="@@USERNAME@@" autocomplete="username" maxlength="64" required autofocus></label><label class="setup-field"><span class="login-field-label" data-i18n="display_name">@@display_name@@</span><input class="rumahl-input" name="displayName" value="@@DISPLAY_NAME@@" autocomplete="name" maxlength="128" required></label><label class="setup-field setup-field--wide"><span class="login-field-label" data-i18n="hostname">@@hostname@@</span><input class="rumahl-input" name="hostname" value="@@HOSTNAME@@" autocomplete="off" autocapitalize="none" spellcheck="false" maxlength="63" required><small class="setup-hint" data-i18n="hostname_hint">@@hostname_hint@@</small></label></div></section><section class="setup-step" data-step="3" data-title-key="step3_title" data-intro-key="step3_intro"><p class="setup-section-label" data-i18n="security_heading">@@security_heading@@</p><div class="setup-field-grid"><label class="setup-field"><span class="login-field-label" data-i18n="password">@@password@@</span><input class="rumahl-input" name="password" type="password" autocomplete="new-password" minlength="15" maxlength="1024" required><small class="setup-hint" data-i18n="password_hint">@@password_hint@@</small></label><label class="setup-field"><span class="login-field-label" data-i18n="password_repeat">@@password_repeat@@</span><input class="rumahl-input" name="passwordConfirmation" type="password" autocomplete="new-password" minlength="15" maxlength="1024" required></label></div><p class="setup-section-label setup-section-label--spaced" data-i18n="recovery_heading">@@recovery_heading@@</p><div class="setup-field-grid"><label class="setup-field"><span class="login-field-label" data-i18n="recovery_heading">@@recovery_heading@@</span><input class="rumahl-input" name="recoveryPassword" type="password" autocomplete="new-password" minlength="15" maxlength="1024" required><small class="setup-hint" data-i18n="recovery_hint">@@recovery_hint@@</small></label><label class="setup-field"><span class="login-field-label" data-i18n="recovery_repeat">@@recovery_repeat@@</span><input class="rumahl-input" name="recoveryPasswordConfirmation" type="password" autocomplete="new-password" minlength="15" maxlength="1024" required></label></div><p class="setup-note"><strong data-i18n="safety_heading">@@safety_heading@@:</strong> <span data-i18n="safety_text">@@safety_text@@</span></p></section><section class="setup-step" data-step="4" data-title-key="step4_title" data-intro-key="step4_intro"><div class="setup-field-grid setup-field-grid--single"><label class="setup-field"><span class="login-field-label" data-i18n="text_size">@@text_size@@</span><select class="rumahl-input" name="textScale" data-setup-text-scale>@@TEXT_SCALE_OPTIONS@@</select></label></div><div class="setup-switch-list"><label class="setup-switch-row"><span class="setup-switch-copy"><strong data-i18n="strong_text">@@strong_text@@</strong><small data-i18n="strong_text_hint">@@strong_text_hint@@</small></span><input type="checkbox" name="strongText" data-setup-a11y="strongText"@@CHECK_STRONG_TEXT@@><span class="setup-switch-visual" aria-hidden="true"></span></label><label class="setup-switch-row"><span class="setup-switch-copy"><strong data-i18n="strong_focus">@@strong_focus@@</strong><small data-i18n="strong_focus_hint">@@strong_focus_hint@@</small></span><input type="checkbox" name="strongFocus" data-setup-a11y="strongFocus"@@CHECK_STRONG_FOCUS@@><span class="setup-switch-visual" aria-hidden="true"></span></label><label class="setup-switch-row"><span class="setup-switch-copy"><strong data-i18n="underline_links">@@underline_links@@</strong><small data-i18n="underline_links_hint">@@underline_links_hint@@</small></span><input type="checkbox" name="underlineLinks" data-setup-a11y="underlineLinks"@@CHECK_UNDERLINE@@><span class="setup-switch-visual" aria-hidden="true"></span></label><label class="setup-switch-row"><span class="setup-switch-copy"><strong data-i18n="reduce_motion">@@reduce_motion@@</strong><small data-i18n="reduce_motion_hint">@@reduce_motion_hint@@</small></span><input type="checkbox" name="reduceMotion" data-setup-a11y="reduceMotion"@@CHECK_REDUCE_MOTION@@><span class="setup-switch-visual" aria-hidden="true"></span></label><label class="setup-switch-row"><span class="setup-switch-copy"><strong data-i18n="reduce_transparency">@@reduce_transparency@@</strong><small data-i18n="reduce_transparency_hint">@@reduce_transparency_hint@@</small></span><input type="checkbox" name="reduceTransparency" data-setup-a11y="reduceTransparency"@@CHECK_REDUCE_TRANSPARENCY@@><span class="setup-switch-visual" aria-hidden="true"></span></label></div><div class="setup-accessibility-preview"><span data-i18n="preview">@@preview@@</span><p data-setup-preview data-i18n="preview_sample">@@preview_sample@@</p></div></section><section class="setup-step" data-step="5" data-title-key="step5_title" data-intro-key="step5_intro"><dl class="setup-review" data-setup-review></dl><p class="setup-hint" data-i18n="review_note">@@review_note@@</p></section><p class="login-status setup-status" role="status" aria-live="polite" data-setup-status></p><footer class="setup-wizard-actions"><button class="btn btn--secondary" type="button" data-setup-back data-setup-nav disabled data-i18n="back">@@back@@</button><button class="btn btn--primary" type="button" data-setup-next data-setup-nav data-i18n="next">@@next@@</button><button class="btn btn--primary setup-submit" type="submit" data-setup-submit data-i18n="submit">@@submit@@</button></footer></form></div></section></main><footer class="setup-footer"><span class="brand"><img src="/icon.svg" width="24" height="24" alt="">rumahl <span>OS</span></span><a href="/device-ca.pem" data-i18n="certificate">@@certificate@@</a></footer></body></html>"#;

fn setup_page_response(
    de: bool,
    error_code: Option<&str>,
    values: &FormValues,
    status: StatusCode,
) -> Response {
    let lang = if de { "de" } else { "en" };
    let error_block = error_code.map_or_else(String::new, |code| {
        format!(
            r#"<p class="error setup-error" role="alert">{}</p>"#,
            escape(error_text(de, code))
        )
    });
    let certificate_label = if de {
        "Gerätezertifikat herunterladen"
    } else {
        "Download device certificate"
    };
    let tokens = rumahl_ui_contracts::ResolvedTheme::stock().compile_css();
    let materials = include_str!("../../frontend/packages/shell/src/shell/materials.css");
    let controls = include_str!("../../frontend/packages/ui/src/components/controls.css");
    let login_css = include_str!("login.css");
    let setup_css = include_str!("setup.css");
    let styles = format!("{tokens}{materials}{controls}{login_css}{setup_css}");
    let mut html = SETUP_TEMPLATE.to_string();
    for (key, de_text, en_text) in UI_TEXT {
        html = html.replace(&format!("@@{key}@@"), if de { de_text } else { en_text });
    }
    let replacements = [
        ("@@LANG@@", lang.to_string()),
        ("@@STYLES@@", styles),
        ("@@ERROR_BLOCK@@", error_block),
        ("@@LOCALE@@", escape(&values.locale)),
        ("@@USERNAME@@", escape(&values.username)),
        ("@@DISPLAY_NAME@@", escape(&values.display_name)),
        ("@@HOSTNAME@@", escape(&values.hostname)),
        (
            "@@LANG_DE_PRESSED@@",
            if values.locale.starts_with("de") {
                "true"
            } else {
                "false"
            }
            .to_owned(),
        ),
        (
            "@@LANG_EN_PRESSED@@",
            if values.locale.starts_with("de") {
                "false"
            } else {
                "true"
            }
            .to_owned(),
        ),
        ("@@COUNTRY_OPTIONS@@", country_options(de, &values.country)),
        ("@@TIMEZONE_OPTIONS@@", timezone_options(&values.timezone)),
        (
            "@@KEYBOARD_OPTIONS@@",
            keyboard_options(de, &values.keyboard),
        ),
        (
            "@@TEXT_SCALE_OPTIONS@@",
            text_scale_options(de, values.accessibility.text_scale),
        ),
        (
            "@@CHECK_STRONG_TEXT@@",
            if values.accessibility.strong_text {
                " checked"
            } else {
                ""
            }
            .to_owned(),
        ),
        (
            "@@CHECK_STRONG_FOCUS@@",
            if values.accessibility.strong_focus {
                " checked"
            } else {
                ""
            }
            .to_owned(),
        ),
        (
            "@@CHECK_UNDERLINE@@",
            if values.accessibility.underline_links {
                " checked"
            } else {
                ""
            }
            .to_owned(),
        ),
        (
            "@@CHECK_REDUCE_MOTION@@",
            if values.accessibility.reduce_motion {
                " checked"
            } else {
                ""
            }
            .to_owned(),
        ),
        (
            "@@CHECK_REDUCE_TRANSPARENCY@@",
            if values.accessibility.reduce_transparency {
                " checked"
            } else {
                ""
            }
            .to_owned(),
        ),
        (
            "@@busy@@",
            if de {
                "Einrichtung läuft …"
            } else {
                "Setting up …"
            }
            .to_owned(),
        ),
        ("@@certificate@@", certificate_label.to_owned()),
    ];
    for (placeholder, value) in replacements {
        html = html.replace(placeholder, &value);
    }
    let mut response = Response::new(Body::from(html));
    *response.status_mut() = status;
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    response.headers_mut().insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; script-src 'self'; connect-src 'self'; img-src 'self' data:; font-src 'self' data:; style-src 'unsafe-inline'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
        ),
    );
    secure_headers(&mut response);
    response
}

fn render_done_page(de: bool, _manual: bool) -> Response {
    let lang = if de { "de" } else { "en" };
    let (title, eyebrow, heading, intro, status, link, restart_button, certificate_label) = if de {
        (
            "Einrichtung abgeschlossen",
            "Erste Einrichtung",
            "Einrichtung abgeschlossen",
            "Alles ist bereit. Du kannst dich jetzt anmelden oder das Gerät neu starten.",
            "Bereit zur Anmeldung.",
            "Zur Anmeldung",
            "Gerät neu starten",
            "Gerätezertifikat herunterladen",
        )
    } else {
        (
            "Setup complete",
            "First-time setup",
            "Setup complete",
            "Everything is ready. You can sign in now or restart the device.",
            "Ready to sign in.",
            "Go to sign in",
            "Restart device",
            "Download device certificate",
        )
    };
    let tokens = rumahl_ui_contracts::ResolvedTheme::stock().compile_css();
    let materials = include_str!("../../frontend/packages/shell/src/shell/materials.css");
    let controls = include_str!("../../frontend/packages/ui/src/components/controls.css");
    let login_css = include_str!("login.css");
    let setup_css = include_str!("setup.css");
    let html = format!(
        r#"<!doctype html><html lang="{lang}" class="shell setup-document" data-theme="com.rumahl.default" data-scheme="light"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover"><title>{title} · rumahl OS</title><link rel="icon" href="/icon.svg" type="image/svg+xml"><link rel="icon" href="/icon-512.png" type="image/png" sizes="512x512"><style>{tokens}{materials}{controls}{login_css}{setup_css}</style><script src="/login/appearance.js"></script><script src="/setup/setup.js" defer></script></head><body class="setup-body" data-setup-done data-setup-manual="false"><main class="setup-main"><section class="setup-window setup-window--done is-ready" data-setup-window><div class="setup-window-bar"><span class="setup-window-brand"><img src="/icon.svg" width="26" height="26" alt="">rumahl <span>OS</span></span><span class="setup-window-eyebrow">{eyebrow}</span></div><div class="setup-wizard setup-wizard--done"><div class="rumahl-avatar rumahl-avatar--lg setup-done-avatar" data-material="theme" aria-hidden="true"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m5 12 4.5 4.5L19 7"/></svg></div><h1>{heading}</h1><p class="setup-intro">{intro}</p><p class="login-status setup-status" role="status" aria-live="polite"><span class="setup-restart-spinner" data-setup-spinner aria-hidden="true" hidden></span><span data-setup-status>{status}</span></p><a class="btn btn--primary setup-submit" href="/login">{link}</a><button class="btn btn--secondary setup-submit" type="button" data-setup-restart>{restart_button}</button></div></section></main><footer class="setup-footer"><span class="brand"><img src="/icon.svg" width="24" height="24" alt="">rumahl <span>OS</span></span><a href="/device-ca.pem">{certificate_label}</a></footer></body></html>"#,
        lang = lang,
        title = escape(title),
        tokens = tokens,
        materials = materials,
        controls = controls,
        login_css = login_css,
        setup_css = setup_css,
        eyebrow = escape(eyebrow),
        heading = escape(heading),
        intro = escape(intro),
        status = escape(status),
        restart_button = escape(restart_button),
        link = escape(link),
        certificate_label = escape(certificate_label),
    );
    let mut response = Response::new(Body::from(html));
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    response.headers_mut().insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; script-src 'self'; connect-src 'self'; img-src 'self' data:; font-src 'self' data:; style-src 'unsafe-inline'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
        ),
    );
    secure_headers(&mut response);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_messages_cover_both_languages() {
        for code in [
            "invalid-username",
            "invalid-display-name",
            "invalid-hostname",
            "password-too-short",
            "password-mismatch",
            "recovery-password-too-short",
            "recovery-password-mismatch",
        ] {
            assert_ne!(error_text(true, code), error_text(false, code), "{code}");
        }
    }

    #[test]
    fn setup_page_escapes_retained_non_secret_values() {
        let response = setup_page_response(
            false,
            Some("password-mismatch"),
            &FormValues {
                username: "\"><script>".to_owned(),
                display_name: "A & B".to_owned(),
                hostname: "device-1".to_owned(),
                locale: "en-US".to_owned(),
                country: "US".to_owned(),
                timezone: "America/New_York".to_owned(),
                keyboard: "us".to_owned(),
                accessibility: SetupAccessibility::default(),
            },
            StatusCode::BAD_REQUEST,
        );
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response.headers()[CONTENT_TYPE], "text/html; charset=utf-8");
        let body = response.into_body();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let bytes = runtime
            .block_on(axum::body::to_bytes(body, 1024 * 1024))
            .unwrap();
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(text.contains("&quot;&gt;&lt;script&gt;"));
        assert!(text.contains("A &amp; B"));
        assert!(!text.contains("<script>"));
        assert!(text.contains("data-setup-form"));
        assert!(text.contains("data-setup-wizard"));
        assert!(text.contains("data-setup-splash"));
        assert!(text.contains("data-setup-language=\"de-DE\""));
        assert!(text.contains("name=\"country\""));
        assert!(text.contains("name=\"timezone\""));
        assert!(text.contains("name=\"strongFocus\""));
        assert!(text.contains("name=\"recoveryPasswordConfirmation\""));
        assert!(text.contains("/setup/setup.js"));
        assert!(text.contains("html[data-login],\nhtml.setup-document"));
        assert!(text.contains(
            "--rumahl-ui-color-canvas-background: var(--rumahl-color-canvas-background)"
        ));
        assert!(!text.contains("@@"));
        assert!(!text.contains("{{lang}}"));
    }

    #[test]
    fn setup_form_rejects_unknown_and_duplicate_fields() {
        assert!(parse_form(b"username=a&username=b").is_none());
        assert!(parse_form(b"username=a&unexpected=1").is_none());
        let parsed = parse_form(b"username=a&displayName=Alice&hostname=rumahl").unwrap();
        assert_eq!(parsed.get("displayName").map(String::as_str), Some("Alice"));
    }

    #[test]
    fn setup_script_is_self_contained() {
        let script = include_str!("setup.js");
        assert!(script.contains("/api/v1/setup/complete"));
        assert!(script.contains("/api/v1/setup/restart"));
        assert!(script.contains("/api/v1/ready"));
        assert!(script.contains("data-setup-done"));
        assert!(script.contains("data-setup-form"));
    }
}
