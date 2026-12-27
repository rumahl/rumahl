//! Authorized installed-app catalog and short-lived, installation-bound asset leases.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::ShellIdentity;
use axum::{
    body::Body,
    http::{HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use rand::Rng;
use rumahl_core::{AppId, InstallationId, PackagePath, RuntimeLogPage, RuntimeLogQuery, SessionId};
use url::Url;

const APP_FILE_BRIDGE: &str = include_str!("app_file_bridge.js");

fn inject_app_file_bridge(bytes: Vec<u8>) -> Vec<u8> {
    let Ok(html) = std::str::from_utf8(&bytes) else {
        return bytes;
    };
    let lower = html.to_ascii_lowercase();
    let Some(index) = lower.rfind("</head>").or_else(|| lower.rfind("</body>")) else {
        return bytes;
    };
    let mut out = String::with_capacity(html.len() + APP_FILE_BRIDGE.len() + 32);
    out.push_str(&html[..index]);
    out.push_str("<script>");
    out.push_str(APP_FILE_BRIDGE);
    out.push_str("</script>");
    out.push_str(&html[index..]);
    out.into_bytes()
}

/// Authorization scope for recovery and normal shell callers. Recovery uses the
/// device's own recovery password session and must not depend on accounts.sqlite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppAccessScope {
    User(ShellIdentity),
    Recovery,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogApp {
    pub id: String,
    pub installation_id: InstallationId,
    pub title: String,
    pub version: String,
    pub launchable: bool,
    /// True for a container app that has no window-capable entrypoint (for
    /// example a background VPN). Such apps stay out of the desktop, launcher
    /// and dock but remain visible in Files, Activity and Settings.
    pub background: bool,
    /// Permission ids the installed app's manifest declares, exposed so the
    /// shell can gate the app <-> OS bridge per method.
    pub capabilities: Vec<String>,
    /// System components the app's manifest requires (for example the
    /// streaming engine capability). Exposed so Settings can show which
    /// shared component an app runs on.
    pub system_capabilities: Vec<String>,
    /// Runtime kind: `"web"`, `"native"` or `"container"`.
    pub runtime: String,
    /// Runtime lifecycle: `"always-on"` (service) or `"on-demand"`.
    pub lifecycle: String,
    /// External services this app ships a connector bundle for.
    pub connectors: Vec<String>,
    /// `"app"` or `"service"` for a signed system package; `None` for ordinary
    /// apps. System services stay out of the desktop/launcher app grid.
    pub system: Option<String>,
}
/// One permission an app's manifest requests, typed for the shell's consent view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPermissionRequestInfo {
    pub permission: String,
    /// `user-selected`, `explicit`, `user-own`, `app-private`, `family-shared`
    /// or `system`.
    pub scope: String,
    pub required: bool,
    pub reason: Option<String>,
}
/// A live grant: what the app may do, on which resources, for how long.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppGrantInfo {
    pub id: String,
    pub permission: String,
    pub scope: String,
    pub resources: Vec<String>,
    /// `durable` (persisted, optionally with an expiry) or `session`
    /// (dies with the consenting browser session).
    pub validity: String,
    /// Unix seconds; `None` means "until revoked".
    pub expires_at: Option<u64>,
}
/// The consent state of one installed app as the calling user sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppGrantState {
    pub requests: Vec<AppPermissionRequestInfo>,
    pub grants: Vec<AppGrantInfo>,
}
/// Storage accounting for one installed app's private data directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppStorageInfo {
    pub used_bytes: u64,
    /// Effective per-app budget at measurement time. In dynamic mode it grows
    /// with usable free space on the data volume; a write above it is refused.
    pub quota_bytes: u64,
    /// Whether the quota is derived dynamically from live filesystem space.
    pub dynamic: bool,
}
/// The recorded runtime environment of an installed app, display-safe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppRuntimeEnvironment {
    /// `web`, `container` or `native`.
    pub runtime: String,
    /// The immutable image reference of a container install; `None` when
    /// nothing was recorded (web/native apps, or an install from before the
    /// record existed).
    pub image: Option<String>,
    /// The image's own environment, without entries whose names could carry
    /// a credential.
    pub entries: Vec<AppRuntimeEnvEntry>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppRuntimeEnvEntry {
    pub name: String,
    pub value: String,
}
/// One user-configured environment variable for an installed container app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEnvironmentEntry {
    pub name: String,
    pub value: String,
}
/// The persisted environment overrides after a successful update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEnvironmentUpdate {
    pub entries: Vec<AppEnvironmentEntry>,
    /// Whether a running container was restarted so the new values apply now.
    pub restarted: bool,
}
/// One effective host port mapping for a declared container service port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppServicePort {
    /// Stable mapping key (`service:containerPort`).
    pub key: String,
    pub service: String,
    pub container_port: u16,
    /// Declared protocols (`tcp`, `udp`) that share this host port.
    pub protocols: Vec<String>,
    /// Host port currently forwarded to `container_port`.
    pub host_port: u16,
    /// Stable OS-assigned automatic port that `None` restores.
    pub automatic_port: u16,
    /// True when the user set a manual host port instead of the OS port.
    pub manual: bool,
    /// Host port requested by the signed manifest, shown only as a hint.
    pub requested_port: Option<u16>,
}
/// One manual port change; `port: None` restores the OS-assigned port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppServicePortChange {
    pub key: String,
    pub port: Option<u16>,
}
/// Effective service port mappings after a successful update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppServicePortUpdate {
    pub ports: Vec<AppServicePort>,
    /// Whether a running container was restarted so the new forwarding
    /// applies immediately.
    pub restarted: bool,
}
/// A user's consent decision, as submitted by the shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantIssue {
    pub permission: String,
    /// Personal-file resource keys the consent covers. Filesystem consent is
    /// always explicit: it names exactly what the app may touch.
    pub resources: Vec<String>,
    pub validity: GrantValidityChoice,
}
/// How long a consented grant stays usable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantValidityChoice {
    /// Bound to the calling user's current browser session.
    Session,
    /// Persisted; `expires_in` bounds it in seconds, `None` keeps it until
    /// the user revokes it.
    Durable { expires_in: Option<u64> },
}
/// One app file access request, authorized per call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppFileAccess {
    pub action: AppFileAction,
    /// Personal-file id of the calling user.
    pub key: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppFileAction {
    Read,
    Write { bytes: Vec<u8> },
}
/// The outcome of an app file access request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppFileOutcome {
    /// The grant covered this file; `name` is the stored file name.
    Allowed { name: String, size: u64 },
    /// The grant covered this file and the content was read.
    Content { name: String, bytes: Vec<u8> },
    /// No file with this id exists in the calling user's personal files.
    Missing,
    /// The authorization engine said no, with the reason the shell needs to
    /// decide between prompting for consent and reporting a hard denial.
    Denied(AppFileDeny),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppFileDeny {
    /// The app never asked for this permission; there is nothing to consent to.
    NoGrant,
    /// The app asked for this permission in its manifest but no grant covers
    /// the file yet — the shell should ask the user for consent.
    ApprovalRequired,
    /// A grant exists, but this specific file is outside its scope.
    OutsideScope,
    /// The account's personal-files budget is exhausted. Consent cannot change
    /// this; the shell reports it instead of asking for consent.
    QuotaExceeded,
}
/// One rendered setting declared by an app manifest, typed for the shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSettingInfo {
    pub key: String,
    pub title: String,
    pub description: Option<String>,
    /// `text`, `number`, `boolean` or `select`.
    pub kind: String,
    pub required: bool,
    pub options: Vec<AppSettingOptionInfo>,
    /// Container environment variable this setting is injected as.
    pub environment: Option<String>,
    /// Signed default value for the declared kind, when present.
    pub default: Option<serde_json::Value>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSettingOptionInfo {
    pub value: String,
    pub label: String,
}
/// The manifest-declared settings for one installed app plus the values the
/// user has stored. Secrets are represented only by their key: the plaintext
/// never crosses this boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSettingsInfo {
    pub app: CatalogApp,
    pub manifest: Vec<AppSettingInfo>,
    pub values: HashMap<String, serde_json::Value>,
    pub secrets: Vec<String>,
}

/// One brokered HTTP request on an app's behalf. The app supplies the URL,
/// method, text body and an allow-listed header set; the OS adds a secret
/// setting as `Authorization` only after the user approved the origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppNetworkRequest {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    /// Setting key whose secret value becomes `Authorization: Bearer …`.
    pub secret: Option<String>,
    pub max_bytes: usize,
}

/// A request after authorization: URL and origin validated, secret attached.
/// The transport performs the actual network call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedNetworkRequest {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub max_bytes: usize,
    /// The origin grant explicitly allows private and loopback destinations.
    pub allow_private: bool,
    /// The app holds the matching network permissions for these destination classes.
    pub allow_public_network: bool,
    pub allow_private_network: bool,
    pub allow_internal_network: bool,
}

/// One origin the user approved for an app installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppNetworkOrigin {
    /// Exact `scheme://host[:port]`.
    pub origin: String,
    /// `durable` or `session`.
    pub validity: String,
    pub expires_at: Option<u64>,
    /// The user approved private and loopback destinations for this origin.
    pub allow_private: bool,
}

/// Why a brokered network request did not run. Consent is a separate outcome
/// so the shell can ask the user instead of reporting a hard failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppNetworkError {
    /// The app did not declare `com.rumahl.os.network`.
    Denied,
    /// The installation, session or manifest is unavailable.
    Unavailable,
    /// The target is malformed or prohibited (credentials, fragment,
    /// link-local address, non-HTTP scheme, non-allow-listed header, …).
    Blocked,
    /// The user has not approved this exact origin yet.
    ConsentRequired { origin: String },
    /// The origin was approved for public internet only; reaching a private
    /// address needs a new private-network consent.
    PrivateConsentRequired { origin: String },
}
/// One entry of an app's private data directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppDataEntry {
    pub name: String,
    pub directory: bool,
    pub size: u64,
}
/// A read-only view of an app's private data directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppData {
    Directory(Vec<AppDataEntry>),
    File {
        bytes: Vec<u8>,
        content_type: &'static str,
    },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppAccessError {
    Denied,
    Unavailable,
    /// A required system component is missing or too old. The Store offers to
    /// install the component and retries the app install.
    SystemComponentRequired {
        capability: String,
        component: Option<String>,
        min_version: Option<String>,
    },
    /// The package previewed by the user is missing, stale or for different
    /// bytes. Non-web installs always require this consent.
    ConsentRequired,
    /// A user-visible action failed with a stable machine-readable code and
    /// an optional safe detail string. The shell localizes the code and can
    /// show the concrete detail instead of a generic failure message.
    Action {
        code: String,
        detail: Option<String>,
        retryable: bool,
    },
}
/// The relative HTTP path of a container app's declared web endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerEndpointInfo {
    pub path: String,
}
/// The runtime activation state of an installed app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeState {
    Running,
    Stopped,
}
impl RuntimeState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Stopped => "stopped",
        }
    }
}
/// A runtime control action requested for an installed app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeAction {
    Status,
    Start,
    Stop,
}
/// One file of a signed directory package, already base64-decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageUploadFile {
    pub path: String,
    pub bytes: Vec<u8>,
}
/// One base64-encoded file of a package upload. The shell hands these to the
/// background operation so base64 decoding and disk writes happen off the HTTP
/// request path and the install call answers immediately.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageEncodedFile {
    pub path: String,
    pub content: String,
}
/// The public result of importing a package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedApp {
    pub id: String,
    pub installation_id: InstallationId,
    pub title: String,
    pub version: String,
}

/// Observable stages of a long-running app action. The shell renders these
/// directly instead of inferring progress from time or polling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppOperationStage {
    Queued,
    Staging,
    Verifying,
    Preparing,
    Starting,
    Finalizing,
    Removing,
    Stopping,
    Completed,
    Failed,
}

impl AppOperationStage {
    pub fn baseline_progress(self) -> u8 {
        match self {
            Self::Queued => 0,
            Self::Staging => 8,
            Self::Verifying => 15,
            Self::Preparing => 25,
            Self::Starting => 5,
            Self::Finalizing => 95,
            Self::Removing => 10,
            Self::Stopping => 10,
            Self::Completed => 100,
            Self::Failed => 100,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Staging => "staging",
            Self::Verifying => "verifying",
            Self::Preparing => "preparing",
            Self::Starting => "starting",
            Self::Finalizing => "finalizing",
            Self::Removing => "removing",
            Self::Stopping => "stopping",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }
}

/// One live progress update from an operation. The percentage is a real
/// backend value (0..100), not a UI interpolation, and `detail` is a short
/// status such as the current image layer or readiness probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppProgressUpdate {
    pub stage: AppOperationStage,
    pub progress: u8,
    pub detail: Option<String>,
}

impl AppProgressUpdate {
    pub fn new(stage: AppOperationStage, progress: u8) -> Self {
        Self {
            stage,
            progress: progress.min(100),
            detail: None,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        let detail: String = detail
            .into()
            .chars()
            .map(|character| {
                if character.is_control() {
                    ' '
                } else {
                    character
                }
            })
            .take(200)
            .collect();
        let detail = detail.trim();
        self.detail = (!detail.is_empty()).then(|| detail.to_owned());
        self
    }
}

/// Callback used by the import path to report real installation progress.
pub type AppProgressReporter = Arc<dyn Fn(AppProgressUpdate) + Send + Sync>;
pub struct AppAsset {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
}
/// The response to one app-host request.
pub enum AppHostResponse {
    /// A static package asset served by the platform.
    Asset(AppAsset),
    /// The launch token was valid for a container app. The platform hands the
    /// browser an app-scoped session cookie and redirects to the app root, so
    /// absolute subresource paths work after the first navigation.
    ContainerLaunch { location: String, cookie: String },
}
/// A resource reference supplied with a capability invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityResource {
    pub namespace: String,
    pub kind: String,
    pub key: String,
}
/// The public result of a capability invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilityOutcome {
    Invoked,
    Denied,
}
impl CapabilityOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Invoked => "invoked",
            Self::Denied => "denied",
        }
    }
}
/// A web provider that must be reached through the shell hosting its iframe
/// (it has no live backend channel).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserDelivery {
    pub app_id: String,
    pub installation_id: String,
}
/// The outcome of a capability invocation plus the provider's result payload
/// (raw JSON text) when the provider returned one, or a browser delivery
/// instruction when the provider is a running web app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityResult {
    pub outcome: CapabilityOutcome,
    pub result: Option<String>,
    pub browser: Option<BrowserDelivery>,
}
/// Every method must re-read installation, grants and live account/session state.
pub trait AppProvider: Send + Sync + 'static {
    fn catalog(&self, identity: ShellIdentity) -> Result<Vec<CatalogApp>, AppAccessError>;
    fn entrypoint(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<String, AppAccessError>;
    /// Resolves a Tier B surface declaration to its signed web entrypoint.
    /// Fails closed when the app has no such surface or it is data-only.
    fn surface_entrypoint(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
        _surface: &str,
    ) -> Result<String, AppAccessError> {
        Err(AppAccessError::Denied)
    }
    fn asset(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        path: &str,
    ) -> Result<AppAsset, AppAccessError>;
    /// Manifest-declared settings for an installed app, in declaration order.
    fn settings(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<Vec<AppSettingInfo>, AppAccessError>;
    /// Stored values by key. Secrets are deliberately absent; use
    /// `app_setting_secrets` for the configured flags.
    fn app_settings_values(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<HashMap<String, serde_json::Value>, AppAccessError> {
        Ok(HashMap::new())
    }
    /// Keys of secrets that currently hold a value. Never the values.
    fn app_setting_secrets(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<Vec<String>, AppAccessError> {
        Ok(Vec::new())
    }
    /// Writes values after validating them against the signed manifest.
    fn update_app_settings(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
        _values: HashMap<String, serde_json::Value>,
    ) -> Result<(), AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Origins the calling user approved for this installation.
    fn app_network_origins(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<Vec<AppNetworkOrigin>, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Records one consent decision for an exact origin.
    fn grant_app_network(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
        _origin: &str,
        _validity: GrantValidityChoice,
        _allow_private: bool,
    ) -> Result<AppNetworkOrigin, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Revokes one origin consent.
    fn revoke_app_network(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
        _origin: &str,
    ) -> Result<(), AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Validates an app network request against the manifest and the user's
    /// origin consents, and attaches the referenced secret server-side.
    fn prepare_app_network(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
        _request: &AppNetworkRequest,
    ) -> Result<PreparedNetworkRequest, AppNetworkError> {
        Err(AppNetworkError::Unavailable)
    }
    /// The declared HTTP endpoint of a container app, if any.
    fn container_endpoint(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<Option<ContainerEndpointInfo>, AppAccessError> {
        Ok(None)
    }
    /// Read-only listing or contents of an app's private data directory.
    fn data(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        path: &str,
    ) -> Result<AppData, AppAccessError>;
    /// Resolves an internal path (`/user/<caller>/...` or `rumahl://home/...`)
    /// to the caller's personal-store id for channel file access. Only the
    /// caller's own home is addressable; grants still apply to the id.
    fn resolve_channel_path(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
        _path: &str,
    ) -> Result<String, AppAccessError> {
        Err(AppAccessError::Denied)
    }
    /// Runtime activation state. Fails closed when no runtime control is wired.
    fn runtime_status(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<RuntimeState, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    fn runtime_usage(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<Option<rumahl_core::RuntimeUsage>, AppAccessError> {
        Ok(None)
    }

    /// Starts an app runtime (used for on-demand apps and manual control).
    fn start_runtime(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<RuntimeState, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }

    /// Starts an app runtime while reporting real readiness progress.
    fn start_runtime_with_progress(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        progress: AppProgressReporter,
    ) -> Result<RuntimeState, AppAccessError> {
        let _ = progress;
        self.start_runtime(identity, installation)
    }
    /// Stops an app runtime while retaining its prepared namespace.
    fn stop_runtime(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<RuntimeState, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Removes an installation and releases its runtime, grants, secrets and data.
    fn uninstall_app(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<(), AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Verifies and installs a signed package uploaded from the shell. Fails
    /// closed when no importer is wired.
    fn import_package(
        &self,
        _identity: ShellIdentity,
        _files: Vec<PackageUploadFile>,
        _allow_unsigned: bool,
    ) -> Result<ImportedApp, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Import path that reports real stages while the operation runs. Older
    /// providers keep the synchronous implementation above.
    fn import_package_with_progress(
        &self,
        identity: ShellIdentity,
        files: Vec<PackageUploadFile>,
        allow_unsigned: bool,
        progress: Option<AppProgressReporter>,
    ) -> Result<ImportedApp, AppAccessError> {
        let _ = progress;
        self.import_package(identity, files, allow_unsigned)
    }
    /// Encoded upload path used by the HTTP gateway: the payload arrives as
    /// base64 text and is decoded inside the background operation thread, so
    /// the request returns its operation snapshot without waiting for the
    /// package bytes to be decoded.
    fn import_package_encoded_with_progress(
        &self,
        identity: ShellIdentity,
        files: Vec<PackageEncodedFile>,
        allow_unsigned: bool,
        progress: Option<AppProgressReporter>,
    ) -> Result<ImportedApp, AppAccessError> {
        use base64::Engine as _;
        let mut decoded = Vec::with_capacity(files.len());
        for file in files {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(file.content.as_bytes())
                .map_err(|_| AppAccessError::Action {
                    code: "invalid-package-file".to_owned(),
                    detail: Some("package file content is not valid base64".to_owned()),
                    retryable: false,
                })?;
            decoded.push(PackageUploadFile {
                path: file.path,
                bytes,
            });
        }
        self.import_package_with_progress(identity, decoded, allow_unsigned, progress)
    }
    /// Authorizes and delivers a capability invocation to the providing app.
    /// Fails closed when no dispatcher is wired.
    fn invoke_capability(
        &self,
        _identity: ShellIdentity,
        _capability: String,
        _resource: Option<CapabilityResource>,
    ) -> Result<CapabilityResult, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Signed stream preferences for a container app. `None` keeps the normal
    /// web presentation; the profile is a preference, never a grant.
    fn stream_presentation(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<Option<StreamProfile>, AppAccessError> {
        Ok(None)
    }
    /// Starts one isolated stream session for an installed app. Fails closed
    /// until a supervisor registers a real engine worker.
    fn start_stream(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
        _profile: &StreamProfile,
        _previous: Option<&str>,
    ) -> Result<StreamSession, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }

    /// Stops the installation's stream session (a folder choice changed).
    fn stop_stream(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<(), AppAccessError> {
        Ok(())
    }

    /// Recovery-mode catalog: all installed apps from the platform snapshot,
    /// independent of the account/session database. Defaults fail closed.
    fn recovery_catalog(&self) -> Result<Vec<CatalogApp>, AppAccessError> {
        Err(AppAccessError::Denied)
    }
    fn recovery_runtime_status(
        &self,
        _installation: InstallationId,
    ) -> Result<RuntimeState, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    fn recovery_start_runtime(
        &self,
        _installation: InstallationId,
    ) -> Result<RuntimeState, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    fn recovery_stop_runtime(
        &self,
        _installation: InstallationId,
    ) -> Result<RuntimeState, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    fn recovery_stop_stream(&self, _installation: InstallationId) -> Result<bool, AppAccessError> {
        Ok(false)
    }

    /// Installed apps that require a capability this app provides and would
    /// be stranded without it. The uninstall flow lists them before deleting.
    fn dependents(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<Vec<AppDependency>, AppAccessError> {
        Ok(Vec::new())
    }

    /// Uninstall the app and the dependents returned by `dependents`.
    fn uninstall_cascade(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<(), AppAccessError> {
        self.uninstall_app(identity, installation)
    }
    /// The consent state of one installed app for the calling user: what the
    /// manifest requests and which grants currently apply.
    fn app_grants(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<AppGrantState, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Issues a grant from an explicit user consent. The provider validates
    /// the request against the app's manifest and the OS permission catalog,
    /// binds session grants to the calling session and persists durable
    /// grants in the platform snapshot. Fails closed when no grant store is
    /// wired.
    fn issue_app_grant(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
        _issue: &GrantIssue,
    ) -> Result<AppGrantInfo, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Revokes a grant the calling user issued. Fails closed when no grant
    /// store is wired.
    fn revoke_app_grant(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
        _grant_id: &str,
    ) -> Result<(), AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Reads or writes one personal file of the calling user on an app's
    /// behalf, authorized per call against the app's grants. Fails closed
    /// when no personal-files store is wired.
    fn app_file(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
        _access: &AppFileAccess,
    ) -> Result<AppFileOutcome, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// The calling user's personal-files usage in bytes. Used by the quota
    /// check; providers without a personal store fail closed (Unavailable) so
    /// a write can never bypass the budget.
    fn personal_files_usage(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<u64, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// One personal entry by id without reading its content. Only the owner's
    /// ids resolve; anything else denies.
    fn personal_files_entry(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
        _key: &str,
    ) -> Result<rumahl_core::PersonalFile, AppAccessError> {
        Err(AppAccessError::Denied)
    }
    /// The recorded runtime environment of an installed app. Fails closed
    /// when no runtime record store is wired.
    fn app_runtime_environment(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<AppRuntimeEnvironment, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Measured storage usage of an installed app's data directory. Fails
    /// closed when no data root is wired.
    fn app_storage(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<AppStorageInfo, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// User-configured environment overrides of a container app.
    fn app_environment(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<Vec<AppEnvironmentEntry>, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Replaces the environment overrides of a container app. Providers that
    /// can reconcile the live runtime restart a running container so the new
    /// values take effect immediately.
    fn update_app_environment(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
        _entries: Vec<AppEnvironmentEntry>,
    ) -> Result<AppEnvironmentUpdate, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Effective runtime lifecycle (`always-on` or `on-demand`) of an app.
    fn app_lifecycle(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<String, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Persists a per-installation lifecycle override and reconciles the live
    /// container: always-on starts it and keeps it restarting, on-demand stops
    /// it and removes the automatic restart policy on the next start.
    fn update_app_lifecycle(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
        _lifecycle: &str,
    ) -> Result<String, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Stable OS-assigned host ports for the app's declared service ports.
    fn app_service_ports(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<Vec<AppServicePort>, AppAccessError> {
        Ok(Vec::new())
    }
    /// Applies manual host-port choices or restores automatic ports and
    /// reconciles a running container so forwarding updates immediately.
    fn update_app_service_ports(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
        _changes: Vec<AppServicePortChange>,
    ) -> Result<AppServicePortUpdate, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Applies a changed per-app memory limit to the live runtime, if present.
    fn set_app_memory_limit(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
        _limit_bytes: u64,
    ) -> Result<(), AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// Best-effort automatic growth of running apps whose custom memory limit
    /// has been reached. Returns the installation ids that were raised.
    fn auto_grow_app_memory_limits(&self, _state_dir: &std::path::Path) -> Vec<String> {
        Vec::new()
    }
    /// Bounded container/runtime output for an installed app. Providers without
    /// runtime log access fail closed.
    fn runtime_logs(
        &self,
        _identity: ShellIdentity,
        _installation: InstallationId,
        _query: &RuntimeLogQuery,
    ) -> Result<RuntimeLogPage, AppAccessError> {
        Err(AppAccessError::Unavailable)
    }
    /// The browser session ended: memory-only grants issued for it must not
    /// outlive it. Best effort by design.
    fn session_ended(&self, _session: SessionId) {}
    /// Registers a short-lived local CLI identity verified by Linux peer UID.
    /// Providers without local account storage reject it.
    fn register_local_session(&self, _identity: ShellIdentity) -> bool {
        false
    }
    fn end_local_session(&self, _session: SessionId) {}
}
/// Validates a container endpoint path before it becomes a redirect target or
/// proxy prefix.
fn valid_container_path(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= 512
        && path != "/launch"
        && !path.starts_with("/launch/")
        && path != "/_rumahl/authorize"
        && !path.contains('%')
        && !path.contains("//")
        && !path.split('/').any(|segment| matches!(segment, "." | ".."))
        && path
            .chars()
            .all(|character| character.is_ascii_graphic() && !matches!(character, '?' | '#' | '\\'))
}

#[derive(Clone)]
struct Lease {
    identity: ShellIdentity,
    installation: InstallationId,
    /// `Some` for a Tier B surface lease; `None` for a normal window lease.
    surface: Option<String>,
    /// `Some` for a container app: the path the browser is redirected to
    /// after the launch token is exchanged for an app-scoped cookie.
    container_path: Option<String>,
    expires: Instant,
}
/// Resolves the dynamic port a hosted app uses for IP-based access.
pub trait AppPortProvider: Send + Sync + 'static {
    /// HTTPS port for the installation.
    fn ensure_port(&self, installation: &str) -> Option<u16>;
    fn port_for(&self, installation: &str) -> Option<u16>;
    fn installation_for_port(&self, port: u16) -> Option<String>;
    fn all_ports(&self) -> Vec<u16>;
    /// Plain HTTP port for the same installation. Providers that cannot split
    /// protocols fall back to the HTTPS mapping (tests and embedded setups).
    fn ensure_http_port(&self, installation: &str) -> Option<u16> {
        self.ensure_port(installation)
    }
    fn http_port_for(&self, installation: &str) -> Option<u16> {
        self.port_for(installation)
    }
    fn installation_for_http_port(&self, port: u16) -> Option<String> {
        self.installation_for_port(port)
    }
}

pub struct AppAccess {
    provider: Arc<dyn AppProvider>,
    shell_origins: Vec<String>,
    device_hosts: Vec<String>,
    host_names: Vec<String>,
    suffixes: Vec<String>,
    port: Option<u16>,
    ports: Option<Arc<dyn AppPortProvider>>,
    leases: Mutex<HashMap<String, Lease>>,
    policies: Option<Arc<dyn crate::PolicyEngine>>,
}
/// Bounded preferences from the signed manifest. The OS resolves them against
/// device limits and user policy; they never select transport or permissions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamProfile {
    pub app_entrypoint: String,
    /// Installed app id, used to place per-user profile data where Files can
    /// browse it.
    pub app_id: Option<String>,
    /// The guest draws its own window chrome (vendor browser tab strip,
    /// address bar and captions), so the shell window can be frameless.
    pub guest_chrome: bool,
    pub width: Option<u16>,
    pub height: Option<u16>,
    pub frame_rate: Option<u8>,
    /// Standard OS home folder the app's Downloads path should use.
    pub downloads_dir: Option<String>,
    pub startup_subapp: Option<String>,
    /// The user granted this installation permission to keep running in the
    /// background after its last window closes. The display stream may stop,
    /// but the runtime instance and its app process stay alive.
    pub background: bool,
}
/// An installed app that would be stranded if a system component was removed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppDependency {
    pub id: String,
    pub title: String,
    pub installation_id: String,
}
/// One already-started engine session. The Shell receives only this opaque
/// descriptor; engine credentials and the socket stay in the supervisor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamSession {
    pub id: String,
    pub title: String,
    /// The guest compositor owns the window chrome and reports move/resize
    /// events. The Shell then hides its own titlebar for this window.
    pub guest_chrome: bool,
    /// The guest bridge reports window gestures/state even when the Shell keeps
    /// its own rumahl titlebar.
    pub window_bridge: bool,
    pub subapp_started: bool,
}
/// A launch is either a web frame on the app's isolated origin or an OS-owned
/// stream window. The two presentations cannot be chosen by the app itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchPresentation {
    Web {
        lease: String,
        frame_url: String,
    },
    Stream {
        session_id: String,
        title: String,
        guest_chrome: bool,
        window_bridge: bool,
        subapp_started: bool,
    },
}
pub struct AppLaunch {
    pub app: CatalogApp,
    pub presentation: LaunchPresentation,
}
pub struct SurfaceLaunch {
    pub app: CatalogApp,
    pub surface: String,
    pub lease: String,
    pub frame_url: String,
}
impl AppAccess {
    pub(crate) fn installed(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
    ) -> Result<CatalogApp, AppAccessError> {
        AppId::parse(id).map_err(|_| AppAccessError::Denied)?;
        self.catalog(identity)?
            .into_iter()
            .find(|app| app.id == id && app.installation_id.to_string() == installation)
            .ok_or(AppAccessError::Denied)
    }
    /// The consent state of one installed app: what its manifest requests and
    /// which grants the calling user has issued.
    pub fn app_grants(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
    ) -> Result<AppGrantState, AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        self.provider.app_grants(identity, app.installation_id)
    }
    /// Issues a grant from an explicit user consent.
    pub fn issue_app_grant(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        issue: &GrantIssue,
    ) -> Result<AppGrantInfo, AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        self.provider
            .issue_app_grant(identity, app.installation_id, issue)
    }
    /// Revokes one of the calling user's grants for an installed app.
    pub fn revoke_app_grant(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        grant_id: &str,
    ) -> Result<(), AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        self.provider
            .revoke_app_grant(identity, app.installation_id, grant_id)
    }
    /// Reads or writes one personal file on an app's behalf, authorized per
    /// call against the app's grants.
    pub fn app_file(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        access: &AppFileAccess,
    ) -> Result<AppFileOutcome, AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        self.app_file_checked(identity, &app.installation_id, access)
    }

    /// Consent-checked access after the app (not the installation) has been
    /// resolved; also the path the channel takes, where the installation is
    /// known but the app id is not.
    fn app_file_checked(
        &self,
        identity: ShellIdentity,
        installation: &InstallationId,
        access: &AppFileAccess,
    ) -> Result<AppFileOutcome, AppAccessError> {
        if let AppFileAction::Write { bytes } = &access.action {
            let quota = self
                .policies
                .clone()
                .map_or(rumahl_core::DEFAULT_PERSONAL_QUOTA_BYTES, |engine| {
                    engine.personal_file_quota(identity.user_id)
                });
            if quota < rumahl_core::UNLIMITED_QUOTA_BYTES {
                let used = self
                    .provider
                    .personal_files_usage(identity, *installation)
                    .map_err(|_| AppAccessError::Unavailable)?;
                let replaced = self
                    .provider
                    .personal_files_entry(identity, *installation, &access.key)
                    .map(|entry| entry.size)
                    .unwrap_or(0);
                if used
                    .saturating_sub(replaced)
                    .saturating_add(bytes.len() as u64)
                    > quota
                {
                    return Ok(AppFileOutcome::Denied(AppFileDeny::QuotaExceeded));
                }
            }
        }
        self.provider.app_file(identity, *installation, access)
    }
    /// The recorded runtime environment of an installed app.
    pub fn app_runtime_environment(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
    ) -> Result<AppRuntimeEnvironment, AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        self.provider
            .app_runtime_environment(identity, app.installation_id)
    }
    /// Measured storage usage of an installed app's data directory.
    pub fn app_storage(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
    ) -> Result<AppStorageInfo, AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        self.provider.app_storage(identity, app.installation_id)
    }
    /// User-configured environment overrides of an installed container app.
    pub fn app_environment(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
    ) -> Result<Vec<AppEnvironmentEntry>, AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        self.provider.app_environment(identity, app.installation_id)
    }
    /// Replaces an installed container app's environment overrides.
    pub fn update_app_environment(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        entries: Vec<AppEnvironmentEntry>,
    ) -> Result<AppEnvironmentUpdate, AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        self.provider
            .update_app_environment(identity, app.installation_id, entries)
    }
    /// Effective runtime lifecycle of an installed app.
    pub fn app_lifecycle(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
    ) -> Result<String, AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        self.provider.app_lifecycle(identity, app.installation_id)
    }
    /// Persists an installed app's runtime lifecycle choice.
    pub fn update_app_lifecycle(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        lifecycle: &str,
    ) -> Result<String, AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        self.provider
            .update_app_lifecycle(identity, app.installation_id, lifecycle)
    }
    /// Stable OS-assigned host ports for an installed container app.
    pub fn app_service_ports(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
    ) -> Result<Vec<AppServicePort>, AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        if app.runtime != "container" {
            return Ok(Vec::new());
        }
        self.provider
            .app_service_ports(identity, app.installation_id)
    }
    /// Applies manual host-port choices for an installed container app.
    pub fn update_app_service_ports(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        changes: Vec<AppServicePortChange>,
    ) -> Result<AppServicePortUpdate, AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        if app.runtime != "container" {
            return Err(AppAccessError::Action {
                code: "app-port-container-only".to_owned(),
                detail: Some("network ports can only be configured for container apps".to_owned()),
                retryable: false,
            });
        }
        self.provider
            .update_app_service_ports(identity, app.installation_id, changes)
    }
    /// Applies a new memory limit to a container app without restarting it.
    pub fn set_app_memory_limit(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        limit_bytes: u64,
    ) -> Result<(), AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        if app.runtime != "container" {
            return Err(AppAccessError::Denied);
        }
        self.provider
            .set_app_memory_limit(identity, app.installation_id, limit_bytes)
    }
    /// Grows soft memory limits of running container apps toward the OS app
    /// budget when they approach their current limit, so a forgotten custom
    /// limit cannot starve an app. Returns installation ids that changed.
    pub fn auto_grow_app_memory_limits(&self, state_dir: &std::path::Path) -> Vec<String> {
        self.provider.auto_grow_app_memory_limits(state_dir)
    }
    /// Bounded container output for an installed app. Only container apps
    /// expose runtime logs; every other runtime fails closed.
    pub fn runtime_logs(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        query: &RuntimeLogQuery,
    ) -> Result<RuntimeLogPage, AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        if app.runtime != "container" {
            return Err(AppAccessError::Denied);
        }
        self.provider
            .runtime_logs(identity, app.installation_id, query)
    }

    /// Drops the memory-only grants of an ended browser session.
    pub fn session_ended(&self, session: SessionId) {
        self.provider.session_ended(session);
    }

    /// Resolves an internal path for a channel app with the invocation's
    /// identity, so an app can use `/user/<user>/...` without ever naming
    /// another account or bypassing the grant on the resolved id.
    pub fn resolve_channel_path(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        path: &str,
    ) -> Result<String, AppAccessError> {
        self.catalog(identity)?
            .into_iter()
            .find(|app| app.installation_id == installation)
            .ok_or(AppAccessError::Denied)?;
        self.provider
            .resolve_channel_path(identity, installation, path)
    }
    /// File access for a channel app, addressed by installation id only: the
    /// identity comes from the user's in-flight capability invocation, never
    /// from the app itself.
    pub fn app_file_for_installation(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        access: &AppFileAccess,
    ) -> Result<AppFileOutcome, AppAccessError> {
        let app = self
            .catalog(identity)?
            .into_iter()
            .find(|app| app.installation_id == installation)
            .ok_or(AppAccessError::Denied)?;
        self.app_file_checked(identity, &app.installation_id, access)
    }
    pub fn new(
        provider: Arc<dyn AppProvider>,
        primary_origin: &Url,
        shell_origins: &[Url],
        suffixes: &[String],
        ports: Option<Arc<dyn AppPortProvider>>,
    ) -> Result<Self, AppAccessError> {
        if primary_origin.scheme() != "https"
            || suffixes.is_empty()
            || suffixes.iter().any(|suffix| {
                let valid = suffix.len() <= 180
                    && suffix.contains('.')
                    && suffix.split('.').all(|label| {
                        !label.is_empty()
                            && label.len() <= 63
                            && !label.starts_with('-')
                            && !label.ends_with('-')
                            && label
                                .bytes()
                                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                    });
                !valid || primary_origin.host_str() == Some(suffix.as_str())
            })
        {
            return Err(AppAccessError::Unavailable);
        }
        let mut origins: Vec<String> = shell_origins
            .iter()
            .map(|origin| origin.origin().ascii_serialization())
            .collect();
        if origins.is_empty() {
            origins.push(primary_origin.origin().ascii_serialization());
        }
        origins.sort();
        origins.dedup();
        let mut unique_suffixes: Vec<String> = Vec::new();
        for suffix in suffixes {
            if !unique_suffixes.contains(suffix) {
                unique_suffixes.push(suffix.clone());
            }
        }
        let device_hosts: Vec<String> = shell_origins
            .iter()
            .filter(|origin| matches!(origin.host(), Some(url::Host::Ipv4(_) | url::Host::Ipv6(_))))
            .filter_map(|origin| origin.host_str().map(str::to_owned))
            .collect();
        let mut host_names: Vec<String> = shell_origins
            .iter()
            .filter_map(|origin| match origin.host() {
                Some(url::Host::Domain(host)) => Some(host.to_owned()),
                _ => None,
            })
            .collect();
        host_names.sort();
        host_names.dedup();
        Ok(Self {
            provider,
            shell_origins: origins,
            device_hosts,
            host_names,
            suffixes: unique_suffixes,
            port: primary_origin.port(),
            ports,
            leases: Mutex::new(HashMap::new()),
            policies: None,
        })
    }
    /// Attach the policy engine so consented app file writes respect the
    /// account's personal-files budget, exactly like the shell's own routes.
    pub fn with_policies(mut self, policies: Arc<dyn crate::PolicyEngine>) -> Self {
        self.policies = Some(policies);
        self
    }
    fn authority_for(&self, installation: InstallationId, suffix: &str) -> String {
        format!(
            "{installation}.{suffix}{}",
            self.port.map_or(String::new(), |port| format!(":{port}"))
        )
    }
    fn authority(&self, installation: InstallationId) -> String {
        self.authority_for(installation, &self.suffixes[0])
    }
    fn known_authority_host(&self, host: &str) -> bool {
        self.device_hosts.iter().any(|candidate| candidate == host)
            || self
                .host_names
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(host))
    }
    pub fn accepts_host(&self, authority: &str) -> bool {
        if let Some((id, _)) = authority.split_once('.')
            && InstallationId::parse(id).is_ok_and(|installation| {
                self.suffixes
                    .iter()
                    .any(|suffix| self.authority_for(installation, suffix) == authority)
            })
        {
            return true;
        }
        let Some((host, port)) = split_ip_port(authority) else {
            return false;
        };
        self.known_authority_host(host)
            && self.ports.as_ref().is_some_and(|ports| {
                ports.installation_for_port(port).is_some()
                    || ports.installation_for_http_port(port).is_some()
            })
    }
    fn host_matches_installation(&self, authority: &str, installation: InstallationId) -> bool {
        if self
            .suffixes
            .iter()
            .any(|suffix| self.authority_for(installation, suffix) == authority)
        {
            return true;
        }
        let Some((host, port)) = split_ip_port(authority) else {
            return false;
        };
        self.known_authority_host(host)
            && self.ports.as_ref().is_some_and(|ports| {
                let name = installation.to_string();
                ports.port_for(&name) == Some(port) || ports.http_port_for(&name) == Some(port)
            })
    }
    fn launch_authority(
        &self,
        installation: InstallationId,
        shell_host: &str,
        scheme: &str,
    ) -> Result<String, AppAccessError> {
        // On the default HTTPS port the Host header has no port, so detect a
        // device IP before stripping an optional port.
        let host = match split_ip_port(shell_host) {
            Some((host, _)) => host,
            None => shell_host,
        };
        if self.known_authority_host(host)
            && let Some(ports) = self.ports.as_ref()
        {
            let name = installation.to_string();
            let port = if scheme == "http" {
                ports.ensure_http_port(&name)
            } else {
                ports.ensure_port(&name)
            }
            .ok_or(AppAccessError::Unavailable)?;
            return Ok(format!("{host}:{port}"));
        }
        let host = host.rsplit_once(':').map_or(host, |(host, _)| host);
        let suffix = format!("apps.{host}");
        if !self.suffixes.iter().any(|candidate| candidate == &suffix) {
            return Err(AppAccessError::Unavailable);
        }
        Ok(self.authority_for(installation, &suffix))
    }
    pub fn frame_sources(&self) -> Vec<String> {
        let mut sources: Vec<String> = self
            .suffixes
            .iter()
            // A wildcard under an IP address literal is not a valid URL host
            // (`https://*.apps.127.0.0.1`). Concrete app hosts for the allocated
            // ports are added below instead.
            .filter(|suffix| {
                let host = suffix.strip_prefix("apps.").unwrap_or(suffix);
                let host = host
                    .strip_prefix('[')
                    .and_then(|host| host.strip_suffix(']'))
                    .unwrap_or(host);
                host.parse::<std::net::IpAddr>().is_err()
            })
            .flat_map(|suffix| {
                let port = self.port.map_or(String::new(), |port| format!(":{port}"));
                [
                    format!("https://*.{suffix}{port}"),
                    format!("http://*.{suffix}{port}"),
                ]
            })
            .collect();
        if self.ports.is_some() {
            // Container apps on a known device host or host name use a port
            // allocated on first launch. The shell HTML is rendered before that
            // port exists, so the CSP must allow the device's own hosts on any
            // port instead of freezing only today's allocations (otherwise an
            // app installed in the current session is blocked by frame-src).
            for host in self.device_hosts.iter().chain(self.host_names.iter()) {
                let authority = if host.contains(':') && !host.starts_with('[') {
                    format!("[{host}]")
                } else {
                    host.clone()
                };
                sources.push(format!("https://{authority}:*"));
                sources.push(format!("http://{authority}:*"));
            }
        }
        sources
    }
    /// Registers a CLI identity after the caller verified the Linux UID.
    /// The provider still checks that the account is active and authenticable.
    pub fn register_local_session(&self, identity: ShellIdentity) -> bool {
        self.provider.register_local_session(identity)
    }
    pub fn end_local_session(&self, session: SessionId) {
        self.provider.end_local_session(session);
    }
    pub fn catalog(&self, identity: ShellIdentity) -> Result<Vec<CatalogApp>, AppAccessError> {
        let apps = self.provider.catalog(identity)?;
        if apps.len() > 256 {
            return Err(AppAccessError::Unavailable);
        }
        Ok(apps)
    }
    /// Catalog lookup for either a signed-in user or the independent recovery
    /// session.
    pub fn scoped_catalog(&self, scope: AppAccessScope) -> Result<Vec<CatalogApp>, AppAccessError> {
        match scope {
            AppAccessScope::User(identity) => self.catalog(identity),
            AppAccessScope::Recovery => {
                let apps = self.provider.recovery_catalog()?;
                if apps.len() > 256 {
                    return Err(AppAccessError::Unavailable);
                }
                Ok(apps)
            }
        }
    }
    /// Runtime status/start/stop for either a signed-in user or the recovery
    /// session. Recovery can also end a streamed app's live session.
    pub fn scoped_runtime(
        &self,
        scope: AppAccessScope,
        id: &str,
        installation: &str,
        action: RuntimeAction,
    ) -> Result<RuntimeState, AppAccessError> {
        AppId::parse(id).map_err(|_| AppAccessError::Denied)?;
        let app = self
            .scoped_catalog(scope)?
            .into_iter()
            .find(|app| app.id == id && app.installation_id.to_string() == installation)
            .ok_or(AppAccessError::Denied)?;
        match scope {
            AppAccessScope::User(identity) => match action {
                RuntimeAction::Status => {
                    self.provider.runtime_status(identity, app.installation_id)
                }
                RuntimeAction::Start => self.provider.start_runtime(identity, app.installation_id),
                RuntimeAction::Stop => self.provider.stop_runtime(identity, app.installation_id),
            },
            AppAccessScope::Recovery => match action {
                RuntimeAction::Status => self.provider.recovery_runtime_status(app.installation_id),
                RuntimeAction::Start => self.provider.recovery_start_runtime(app.installation_id),
                RuntimeAction::Stop => {
                    match self.provider.recovery_stop_runtime(app.installation_id) {
                        Err(AppAccessError::Unavailable) => {
                            if self.provider.recovery_stop_stream(app.installation_id)? {
                                Ok(RuntimeState::Stopped)
                            } else {
                                Err(AppAccessError::Unavailable)
                            }
                        }
                        other => other,
                    }
                }
            },
        }
    }
    /// Restart one app's runtime from the recovery session. Container/native
    /// apps stop and start through the runtime controller; a streamed app has
    /// no container runtime, so ending its stream session is the restart.
    pub fn recovery_restart(
        &self,
        id: &str,
        installation: &str,
    ) -> Result<RuntimeState, AppAccessError> {
        AppId::parse(id).map_err(|_| AppAccessError::Denied)?;
        let app = self
            .scoped_catalog(AppAccessScope::Recovery)?
            .into_iter()
            .find(|app| app.id == id && app.installation_id.to_string() == installation)
            .ok_or(AppAccessError::Denied)?;
        match self.provider.recovery_stop_runtime(app.installation_id) {
            Ok(_) => self.provider.recovery_start_runtime(app.installation_id),
            Err(AppAccessError::Unavailable) => {
                if self.provider.recovery_stop_stream(app.installation_id)? {
                    Ok(RuntimeState::Stopped)
                } else {
                    Err(AppAccessError::Unavailable)
                }
            }
            Err(error) => Err(error),
        }
    }
    /// Whether an installed, owned app is presented as a stream. The app
    /// settings UI uses this to offer the OS folder choices.
    /// Stop the app's stream session so the next launch picks up new folders.
    pub fn stop_stream(
        &self,
        identity: ShellIdentity,
        installation: &str,
    ) -> Result<(), AppAccessError> {
        let installation =
            InstallationId::parse(installation).map_err(|_| AppAccessError::Denied)?;
        self.provider.stop_stream(identity, installation)
    }

    pub fn stream_app(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
    ) -> Result<bool, AppAccessError> {
        AppId::parse(id).map_err(|_| AppAccessError::Denied)?;
        let app = self
            .catalog(identity)?
            .into_iter()
            .find(|app| app.id == id && app.installation_id.to_string() == installation)
            .ok_or(AppAccessError::Denied)?;
        Ok(self
            .provider
            .stream_presentation(identity, app.installation_id)?
            .is_some())
    }

    pub fn settings(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
    ) -> Result<AppSettingsInfo, AppAccessError> {
        AppId::parse(id).map_err(|_| AppAccessError::Denied)?;
        let app = self
            .catalog(identity)?
            .into_iter()
            .find(|app| app.id == id && app.installation_id.to_string() == installation)
            .ok_or(AppAccessError::Denied)?;
        let manifest = self.provider.settings(identity, app.installation_id)?;
        let values = self
            .provider
            .app_settings_values(identity, app.installation_id)?;
        let secrets = self
            .provider
            .app_setting_secrets(identity, app.installation_id)?;
        Ok(AppSettingsInfo {
            app,
            manifest,
            values,
            secrets,
        })
    }

    /// Persists manifest-declared setting values for one installation.
    pub fn update_settings(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        values: HashMap<String, serde_json::Value>,
    ) -> Result<(), AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        self.provider
            .update_app_settings(identity, app.installation_id, values)
    }

    /// Origins the calling user approved for this app installation.
    pub fn network_origins(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
    ) -> Result<Vec<AppNetworkOrigin>, AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        self.provider
            .app_network_origins(identity, app.installation_id)
    }

    /// Records a user consent for one exact network origin.
    pub fn grant_network_origin(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        origin: &str,
        validity: GrantValidityChoice,
        allow_private: bool,
    ) -> Result<AppNetworkOrigin, AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        self.provider.grant_app_network(
            identity,
            app.installation_id,
            origin,
            validity,
            allow_private,
        )
    }

    /// Revokes a network origin consent.
    pub fn revoke_network_origin(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        origin: &str,
    ) -> Result<(), AppAccessError> {
        let app = self.installed(identity, id, installation)?;
        self.provider
            .revoke_app_network(identity, app.installation_id, origin)
    }

    /// Authorizes one brokered network request. The transport still validates
    /// the target independently before opening a socket.
    pub fn prepare_network_request(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        request: &AppNetworkRequest,
    ) -> Result<PreparedNetworkRequest, AppNetworkError> {
        let app = self
            .installed(identity, id, installation)
            .map_err(|_| AppNetworkError::Denied)?;
        self.provider
            .prepare_app_network(identity, app.installation_id, request)
    }
    pub fn data(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        path: &str,
    ) -> Result<AppData, AppAccessError> {
        AppId::parse(id).map_err(|_| AppAccessError::Denied)?;
        let app = self
            .catalog(identity)?
            .into_iter()
            .find(|app| app.id == id && app.installation_id.to_string() == installation)
            .ok_or(AppAccessError::Denied)?;
        self.provider.data(identity, app.installation_id, path)
    }
    pub fn uninstall(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
    ) -> Result<(), AppAccessError> {
        AppId::parse(id).map_err(|_| AppAccessError::Denied)?;
        let app = self
            .catalog(identity)?
            .into_iter()
            .find(|app| app.id == id && app.installation_id.to_string() == installation)
            .ok_or(AppAccessError::Denied)?;
        self.provider.uninstall_app(identity, app.installation_id)
    }
    pub fn dependents(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
    ) -> Result<Vec<AppDependency>, AppAccessError> {
        AppId::parse(id).map_err(|_| AppAccessError::Denied)?;
        let app = self
            .catalog(identity)?
            .into_iter()
            .find(|app| app.id == id && app.installation_id.to_string() == installation)
            .ok_or(AppAccessError::Denied)?;
        self.provider.dependents(identity, app.installation_id)
    }
    pub fn uninstall_cascade(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
    ) -> Result<(), AppAccessError> {
        AppId::parse(id).map_err(|_| AppAccessError::Denied)?;
        let app = self
            .catalog(identity)?
            .into_iter()
            .find(|app| app.id == id && app.installation_id.to_string() == installation)
            .ok_or(AppAccessError::Denied)?;
        self.provider
            .uninstall_cascade(identity, app.installation_id)
    }
    pub fn runtime(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        action: RuntimeAction,
    ) -> Result<RuntimeState, AppAccessError> {
        AppId::parse(id).map_err(|_| AppAccessError::Denied)?;
        let app = self
            .catalog(identity)?
            .into_iter()
            .find(|app| app.id == id && app.installation_id.to_string() == installation)
            .ok_or(AppAccessError::Denied)?;
        match action {
            RuntimeAction::Status => self.provider.runtime_status(identity, app.installation_id),
            RuntimeAction::Start => self.provider.start_runtime(identity, app.installation_id),
            RuntimeAction::Stop => self.provider.stop_runtime(identity, app.installation_id),
        }
    }

    pub fn runtime_with_progress(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        action: RuntimeAction,
        progress: AppProgressReporter,
    ) -> Result<RuntimeState, AppAccessError> {
        AppId::parse(id).map_err(|_| AppAccessError::Denied)?;
        let app = self
            .catalog(identity)?
            .into_iter()
            .find(|app| app.id == id && app.installation_id.to_string() == installation)
            .ok_or(AppAccessError::Denied)?;
        match action {
            RuntimeAction::Start => {
                self.provider
                    .start_runtime_with_progress(identity, app.installation_id, progress)
            }
            RuntimeAction::Stop => {
                progress(
                    AppProgressUpdate::new(AppOperationStage::Stopping, 15)
                        .with_detail("Stopping app"),
                );
                let state = self.provider.stop_runtime(identity, app.installation_id)?;
                progress(
                    AppProgressUpdate::new(AppOperationStage::Stopping, 95)
                        .with_detail("App stopped"),
                );
                Ok(state)
            }
            RuntimeAction::Status => {
                let _ = progress;
                self.provider.runtime_status(identity, app.installation_id)
            }
        }
    }
    pub fn runtime_monitor(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        include_usage: bool,
    ) -> Result<(RuntimeState, Option<rumahl_core::RuntimeUsage>), AppAccessError> {
        AppId::parse(id).map_err(|_| AppAccessError::Denied)?;
        let app = self
            .catalog(identity)?
            .into_iter()
            .find(|app| app.id == id && app.installation_id.to_string() == installation)
            .ok_or(AppAccessError::Denied)?;
        let state = self
            .provider
            .runtime_status(identity, app.installation_id)?;
        let usage = if include_usage && state.as_str() == "running" {
            self.provider
                .runtime_usage(identity, app.installation_id)
                .ok()
                .flatten()
        } else {
            None
        };
        Ok((state, usage))
    }

    pub fn import_package(
        &self,
        identity: ShellIdentity,
        files: Vec<PackageUploadFile>,
        allow_unsigned: bool,
    ) -> Result<ImportedApp, AppAccessError> {
        self.provider
            .import_package(identity, files, allow_unsigned)
    }
    pub fn import_package_with_progress(
        &self,
        identity: ShellIdentity,
        files: Vec<PackageUploadFile>,
        allow_unsigned: bool,
        progress: Option<AppProgressReporter>,
    ) -> Result<ImportedApp, AppAccessError> {
        self.provider
            .import_package_with_progress(identity, files, allow_unsigned, progress)
    }
    pub fn import_package_encoded_with_progress(
        &self,
        identity: ShellIdentity,
        files: Vec<PackageEncodedFile>,
        allow_unsigned: bool,
        progress: Option<AppProgressReporter>,
    ) -> Result<ImportedApp, AppAccessError> {
        self.provider.import_package_encoded_with_progress(
            identity,
            files,
            allow_unsigned,
            progress,
        )
    }
    pub fn invoke_capability(
        &self,
        identity: ShellIdentity,
        capability: String,
        resource: Option<CapabilityResource>,
    ) -> Result<CapabilityResult, AppAccessError> {
        self.provider
            .invoke_capability(identity, capability, resource)
    }
    pub fn launch(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        previous: Option<&str>,
        shell_host: &str,
    ) -> Result<AppLaunch, AppAccessError> {
        self.launch_with_folders_for_scheme(
            identity,
            id,
            installation,
            previous,
            None,
            None,
            shell_host,
            "https",
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn launch_with_folders(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        previous: Option<&str>,
        downloads_dir: Option<&str>,
        subapp: Option<&str>,
        shell_host: &str,
    ) -> Result<AppLaunch, AppAccessError> {
        self.launch_with_folders_for_scheme(
            identity,
            id,
            installation,
            previous,
            downloads_dir,
            subapp,
            shell_host,
            "https",
        )
    }

    /// Launches an app using the protocol the shell request arrived on. The
    /// frame origin must match the shell origin (HTTP shell -> HTTP app frame,
    /// HTTPS shell -> HTTPS app frame) so mixed-content rules and cookies work.
    #[allow(clippy::too_many_arguments)]
    pub fn launch_with_folders_for_scheme(
        &self,
        identity: ShellIdentity,
        id: &str,
        installation: &str,
        previous: Option<&str>,
        downloads_dir: Option<&str>,
        subapp: Option<&str>,
        shell_host: &str,
        scheme: &str,
    ) -> Result<AppLaunch, AppAccessError> {
        let scheme = if scheme == "http" { "http" } else { "https" };
        AppId::parse(id).map_err(|_| AppAccessError::Denied)?;
        let app = self
            .catalog(identity)?
            .into_iter()
            .find(|app| {
                app.id == id && app.installation_id.to_string() == installation && app.launchable
            })
            .ok_or(AppAccessError::Denied)?;
        if let Some(mut profile) = self
            .provider
            .stream_presentation(identity, app.installation_id)?
        {
            if let Some(downloads) = downloads_dir {
                profile.downloads_dir = Some(downloads.to_owned());
            }
            if previous.is_some_and(|session| !valid_stream_id(session)) {
                return Err(AppAccessError::Denied);
            }
            if let Some(subapp) = subapp {
                if !crate::stream_files::subapp_id_ok(subapp) || previous.is_some() {
                    return Err(AppAccessError::Denied);
                }
                profile.startup_subapp = Some(subapp.to_owned());
            }
            let session =
                self.provider
                    .start_stream(identity, app.installation_id, &profile, previous)?;
            if !valid_stream_id(&session.id)
                || session.title.is_empty()
                || session.title.len() > 128
                || session.title.chars().any(char::is_control)
            {
                return Err(AppAccessError::Unavailable);
            }
            return Ok(AppLaunch {
                app,
                presentation: LaunchPresentation::Stream {
                    session_id: session.id,
                    title: session.title,
                    guest_chrome: session.guest_chrome,
                    window_bridge: session.window_bridge,
                    subapp_started: session.subapp_started,
                },
            });
        }
        if subapp.is_some() {
            return Err(AppAccessError::Denied);
        }
        let (entry, container_path) = if app.runtime == "container" {
            let endpoint = self
                .provider
                .container_endpoint(identity, app.installation_id)?
                .ok_or(AppAccessError::Denied)?;
            if !valid_container_path(&endpoint.path) {
                return Err(AppAccessError::Unavailable);
            }
            let state = self.provider.start_runtime(identity, app.installation_id)?;
            if state != RuntimeState::Running {
                return Err(AppAccessError::Action {
                    code: "app-runtime-not-running".to_owned(),
                    detail: Some(format!("{} did not reach the running state", app.title)),
                    retryable: true,
                });
            }
            (String::new(), Some(endpoint.path))
        } else {
            let entry = self.provider.entrypoint(identity, app.installation_id)?;
            PackagePath::parse(&entry).map_err(|_| AppAccessError::Unavailable)?;
            (entry, None)
        };
        let mut leases = self
            .leases
            .lock()
            .map_err(|_| AppAccessError::Unavailable)?;
        let now = Instant::now();
        leases.retain(|_, lease| lease.expires > now);
        let token = if let Some(previous) = previous {
            leases
                .get(previous)
                .filter(|lease| {
                    lease.identity == identity
                        && lease.installation == app.installation_id
                        && lease.surface.is_none()
                        && lease.container_path == container_path
                })
                .ok_or(AppAccessError::Denied)?;
            previous.to_owned()
        } else {
            if leases.len() >= 1024
                || leases
                    .values()
                    .filter(|lease| lease.identity == identity)
                    .count()
                    >= 32
            {
                return Err(AppAccessError::Unavailable);
            }
            let mut random = [0_u8; 32];
            rand::rng().fill_bytes(&mut random);
            random.iter().map(|byte| format!("{byte:02x}")).collect()
        };
        leases.insert(
            token.clone(),
            Lease {
                identity,
                installation: app.installation_id,
                surface: None,
                container_path: container_path.clone(),
                expires: now + Duration::from_secs(90),
            },
        );
        let authority = self.launch_authority(app.installation_id, shell_host, scheme)?;
        let frame_url = match container_path {
            Some(path) => format!("{scheme}://{authority}/launch/{token}{path}"),
            None => format!("{scheme}://{authority}/launch/{token}/{entry}"),
        };
        Ok(AppLaunch {
            app,
            presentation: LaunchPresentation::Web {
                lease: token,
                frame_url,
            },
        })
    }
    pub fn surface(
        &self,
        identity: ShellIdentity,
        installation: &str,
        surface_id: &str,
        previous: Option<&str>,
    ) -> Result<SurfaceLaunch, AppAccessError> {
        self.surface_for_scheme(identity, installation, surface_id, previous, "https")
    }

    pub fn surface_for_scheme(
        &self,
        identity: ShellIdentity,
        installation: &str,
        surface_id: &str,
        previous: Option<&str>,
        scheme: &str,
    ) -> Result<SurfaceLaunch, AppAccessError> {
        let scheme = if scheme == "http" { "http" } else { "https" };
        rumahl_core::ContributionId::parse(surface_id).map_err(|_| AppAccessError::Denied)?;
        let app = self
            .catalog(identity)?
            .into_iter()
            .find(|app| app.installation_id.to_string() == installation && app.launchable)
            .ok_or(AppAccessError::Denied)?;
        let entry = self
            .provider
            .surface_entrypoint(identity, app.installation_id, surface_id)?;
        PackagePath::parse(&entry).map_err(|_| AppAccessError::Unavailable)?;
        let mut leases = self
            .leases
            .lock()
            .map_err(|_| AppAccessError::Unavailable)?;
        let now = Instant::now();
        leases.retain(|_, lease| lease.expires > now);
        let token = if let Some(previous) = previous {
            leases
                .get(previous)
                .filter(|lease| {
                    lease.identity == identity
                        && lease.installation == app.installation_id
                        && lease.surface.as_deref() == Some(surface_id)
                })
                .ok_or(AppAccessError::Denied)?;
            previous.to_owned()
        } else {
            if leases.len() >= 1024
                || leases
                    .values()
                    .filter(|lease| lease.identity == identity)
                    .count()
                    >= 32
            {
                return Err(AppAccessError::Unavailable);
            }
            let mut random = [0_u8; 32];
            rand::rng().fill_bytes(&mut random);
            random.iter().map(|byte| format!("{byte:02x}")).collect()
        };
        leases.insert(
            token.clone(),
            Lease {
                identity,
                installation: app.installation_id,
                surface: Some(surface_id.to_owned()),
                container_path: None,
                expires: now + Duration::from_secs(90),
            },
        );
        let frame_url = format!(
            "{scheme}://{}/launch/{token}/{entry}",
            self.authority(app.installation_id)
        );
        Ok(SurfaceLaunch {
            app,
            surface: surface_id.to_owned(),
            lease: token,
            frame_url,
        })
    }

    pub fn resource(&self, host: &str, path: &str) -> Result<AppHostResponse, AppAccessError> {
        self.resource_for_scheme(host, path, "https")
    }

    pub fn resource_for_scheme(
        &self,
        host: &str,
        path: &str,
        scheme: &str,
    ) -> Result<AppHostResponse, AppAccessError> {
        let scheme = if scheme == "http" { "http" } else { "https" };
        let rest = path
            .strip_prefix("/launch/")
            .ok_or(AppAccessError::Denied)?;
        let (token, asset) = rest.split_once('/').ok_or(AppAccessError::Denied)?;
        if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(AppAccessError::Denied);
        }
        let lease = self
            .leases
            .lock()
            .map_err(|_| AppAccessError::Unavailable)?
            .get(token)
            .filter(|lease| lease.expires > Instant::now())
            .cloned()
            .ok_or(AppAccessError::Denied)?;
        if !self.host_matches_installation(host, lease.installation) {
            return Err(AppAccessError::Denied);
        }
        if let Some(location) = lease.container_path {
            return Ok(AppHostResponse::ContainerLaunch {
                location,
                cookie: container_session_cookie(lease.installation, token, scheme),
            });
        }
        PackagePath::parse(asset).map_err(|_| AppAccessError::Denied)?;
        self.provider
            .asset(lease.identity, lease.installation, asset)
            .map(AppHostResponse::Asset)
    }

    /// Validates the app-scoped cookie that nginx sends as an auth subrequest.
    /// The cookie is the launch token; it is bound to one installation and
    /// expires with the lease.
    pub fn authorize_container(
        &self,
        host: &str,
        cookie_header: Option<&str>,
    ) -> Result<(), AppAccessError> {
        self.authorize_container_for_scheme(host, cookie_header, "https")
    }

    pub fn authorize_container_for_scheme(
        &self,
        host: &str,
        cookie_header: Option<&str>,
        scheme: &str,
    ) -> Result<(), AppAccessError> {
        let Some(installation) = self.installation_for_authority(host) else {
            return Err(AppAccessError::Denied);
        };
        let name = app_cookie_name(installation, scheme);
        let Some(cookie_header) = cookie_header else {
            return Err(AppAccessError::Denied);
        };
        let token = cookie_header.split(';').find_map(|pair| {
            let (key, value) = pair.trim().split_once('=')?;
            (key == name).then_some(value)
        });
        let Some(token) = token else {
            return Err(AppAccessError::Denied);
        };
        if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(AppAccessError::Denied);
        }
        let leases = self
            .leases
            .lock()
            .map_err(|_| AppAccessError::Unavailable)?;
        leases
            .get(token)
            .filter(|lease| {
                lease.expires > Instant::now()
                    && lease.installation == installation
                    && lease.container_path.is_some()
            })
            .map(|_| ())
            .ok_or(AppAccessError::Denied)
    }

    fn installation_for_authority(&self, authority: &str) -> Option<InstallationId> {
        if let Some((id, _)) = authority.split_once('.')
            && let Ok(installation) = InstallationId::parse(id)
        {
            return self
                .host_matches_installation(authority, installation)
                .then_some(installation);
        }
        // Device-IP app access uses an allocated TLS port instead of a
        // per-installation host name. IPv4 addresses contain dots, so this
        // branch must be reachable even when `split_once` matched.
        let (_, port) = split_ip_port(authority)?;
        let ports = self.ports.as_ref()?;
        let installation = ports
            .installation_for_port(port)
            .or_else(|| ports.installation_for_http_port(port))
            .and_then(|value| InstallationId::parse(&value).ok())?;
        self.host_matches_installation(authority, installation)
            .then_some(installation)
    }
    pub fn asset_response(&self, host: &str, asset: AppAsset) -> Response {
        self.asset_response_for_scheme(host, asset, "https")
    }
    pub fn asset_response_for_scheme(&self, host: &str, asset: AppAsset, scheme: &str) -> Response {
        let scheme = if scheme == "http" { "http" } else { "https" };
        let bytes = if asset.content_type.starts_with("text/html") {
            inject_app_file_bridge(asset.bytes)
        } else {
            asset.bytes
        };
        let mut response = Response::new(Body::from(bytes));
        let origin = format!("{scheme}://{host}");
        // CSP frame-ancestors cannot express bracketed IPv6 literals; keep all
        // expressible shell origins and fall back to 'self' if none remain.
        let frame_ancestors: Vec<&str> = self
            .shell_origins
            .iter()
            .map(String::as_str)
            .filter(|candidate| !candidate.contains("://["))
            .collect();
        let frame_ancestors = if frame_ancestors.is_empty() {
            "'self'".to_owned()
        } else {
            frame_ancestors.join(" ")
        };
        let csp = format!(
            "sandbox allow-scripts; default-src 'none'; script-src {origin} 'unsafe-inline'; style-src {origin} 'unsafe-inline'; img-src {origin} data:; font-src {origin}; connect-src {origin}; frame-src 'none'; form-action 'none'; base-uri 'none'; object-src 'none'; frame-ancestors {frame_ancestors}"
        );
        let headers = response.headers_mut();
        headers.insert("content-type", HeaderValue::from_static(asset.content_type));
        headers.insert(
            "content-security-policy",
            HeaderValue::from_str(&csp).expect("validated app origin"),
        );
        headers.insert(
            "cache-control",
            HeaderValue::from_static("private, no-store"),
        );
        headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
        headers.insert(
            "x-content-type-options",
            HeaderValue::from_static("nosniff"),
        );
        // Sandboxed ES-module requests have an opaque Origin; never allow credentials.
        headers.insert(
            "access-control-allow-origin",
            HeaderValue::from_static("null"),
        );
        headers.insert(
            "permissions-policy",
            HeaderValue::from_static(
                "camera=(), microphone=(), geolocation=(), payment=(), usb=()",
            ),
        );
        response
    }
}
/// Session ids are canonical lowercase UUIDs; the gateway and the engine both
/// reject anything else before it reaches a socket path.
fn valid_stream_id(value: &str) -> bool {
    uuid::Uuid::try_parse(value)
        .ok()
        .is_some_and(|parsed| parsed.to_string() == value)
}

pub fn app_error(error: AppAccessError) -> Response {
    let mut response = match error {
        AppAccessError::Denied => {
            let mut response = Response::new(Body::empty());
            *response.status_mut() = StatusCode::NOT_FOUND;
            response
        }
        AppAccessError::Unavailable => {
            let mut response = Response::new(Body::empty());
            *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
            response
        }
        AppAccessError::SystemComponentRequired {
            capability,
            component,
            min_version,
        } => {
            let mut response = axum::Json(serde_json::json!({
                "error": "system-component-required",
                "capability": capability,
                "component": component,
                "minVersion": min_version,
            }))
            .into_response();
            *response.status_mut() = StatusCode::CONFLICT;
            response
        }
        AppAccessError::ConsentRequired => {
            let mut response = Response::new(Body::empty());
            *response.status_mut() = StatusCode::CONFLICT;
            response
        }
        AppAccessError::Action {
            code,
            detail,
            retryable,
        } => {
            let status = if retryable {
                StatusCode::SERVICE_UNAVAILABLE
            } else {
                StatusCode::UNPROCESSABLE_ENTITY
            };
            let mut response = axum::Json(serde_json::json!({
                "error": "action-failed",
                "code": code,
                "detail": detail,
                "retryable": retryable,
            }))
            .into_response();
            *response.status_mut() = status;
            response
        }
    };
    response
        .headers_mut()
        .insert("cache-control", HeaderValue::from_static("no-store"));
    response
}

impl crate::app_channel::ChannelFiles for AppAccess {
    fn access(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        access: &AppFileAccess,
    ) -> Result<AppFileOutcome, AppAccessError> {
        self.app_file_for_installation(identity, installation, access)
    }

    fn resolve(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        path: &str,
    ) -> Result<String, AppAccessError> {
        self.resolve_channel_path(identity, installation, path)
    }
}

fn app_cookie_name(installation: InstallationId, scheme: &str) -> String {
    if scheme == "http" {
        format!("rumahl_app_{installation}")
    } else {
        format!("__Host-rumahl_app_{installation}")
    }
}

fn container_session_cookie(installation: InstallationId, token: &str, scheme: &str) -> String {
    // A session cookie: the launch token itself expires with the 90-second
    // lease, and the shell renews that lease while the app window is open.
    if scheme == "http" {
        format!(
            "{name}={token}; Path=/; HttpOnly; SameSite=Lax",
            name = app_cookie_name(installation, scheme)
        )
    } else {
        format!(
            "{name}={token}; Path=/; HttpOnly; Secure; SameSite=Lax",
            name = app_cookie_name(installation, scheme)
        )
    }
}

fn split_ip_port(authority: &str) -> Option<(&str, u16)> {
    let (host, port) = authority.rsplit_once(':')?;
    let port = port.parse().ok()?;
    Some((host, port))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rumahl_core::{SessionId, UserId};
    struct Provider {
        owner: ShellIdentity,
        installation: InstallationId,
        stream: Option<StreamProfile>,
    }
    impl AppProvider for Provider {
        fn catalog(&self, identity: ShellIdentity) -> Result<Vec<CatalogApp>, AppAccessError> {
            Ok(if identity == self.owner {
                vec![CatalogApp {
                    id: "com.rumahl.test".into(),
                    installation_id: self.installation,
                    title: "Test".into(),
                    version: "1.0.0".into(),
                    launchable: true,
                    background: false,
                    capabilities: vec!["com.rumahl.os.window".into()],
                    system_capabilities: vec![],
                    runtime: "web".into(),
                    lifecycle: "on-demand".into(),
                    connectors: vec![],
                    system: None,
                }]
            } else {
                vec![]
            })
        }
        fn runtime_status(
            &self,
            _: ShellIdentity,
            _: InstallationId,
        ) -> Result<RuntimeState, AppAccessError> {
            Ok(RuntimeState::Running)
        }
        fn uninstall_app(
            &self,
            identity: ShellIdentity,
            installation: InstallationId,
        ) -> Result<(), AppAccessError> {
            if identity == self.owner && installation == self.installation {
                Ok(())
            } else {
                Err(AppAccessError::Denied)
            }
        }
        fn import_package(
            &self,
            _: ShellIdentity,
            _: Vec<PackageUploadFile>,
            _: bool,
        ) -> Result<ImportedApp, AppAccessError> {
            Ok(ImportedApp {
                id: "com.rumahl.test".into(),
                installation_id: self.installation,
                title: "Test".into(),
                version: "1.0.0".into(),
            })
        }
        fn entrypoint(
            &self,
            _: ShellIdentity,
            _: InstallationId,
        ) -> Result<String, AppAccessError> {
            Ok("web/index.html".into())
        }
        fn surface_entrypoint(
            &self,
            identity: ShellIdentity,
            installation: InstallationId,
            surface: &str,
        ) -> Result<String, AppAccessError> {
            if identity == self.owner
                && installation == self.installation
                && surface == "com.rumahl.test.desktop"
            {
                Ok("web/surface.html".into())
            } else {
                Err(AppAccessError::Denied)
            }
        }
        fn asset(
            &self,
            identity: ShellIdentity,
            installation: InstallationId,
            _: &str,
        ) -> Result<AppAsset, AppAccessError> {
            if identity != self.owner || installation != self.installation {
                return Err(AppAccessError::Denied);
            }
            Ok(AppAsset {
                bytes: b"test".to_vec(),
                content_type: "text/html; charset=utf-8",
            })
        }
        fn settings(
            &self,
            identity: ShellIdentity,
            installation: InstallationId,
        ) -> Result<Vec<AppSettingInfo>, AppAccessError> {
            if identity != self.owner || installation != self.installation {
                return Err(AppAccessError::Denied);
            }
            Ok(vec![AppSettingInfo {
                key: "server.url".into(),
                title: "Server URL".into(),
                description: Some("Backend endpoint".into()),
                kind: "text".into(),
                required: true,
                options: Vec::new(),
                environment: None,
                default: None,
            }])
        }
        fn data(
            &self,
            identity: ShellIdentity,
            installation: InstallationId,
            _: &str,
        ) -> Result<AppData, AppAccessError> {
            if identity != self.owner || installation != self.installation {
                return Err(AppAccessError::Denied);
            }
            Ok(AppData::Directory(vec![AppDataEntry {
                name: "notes.db".into(),
                directory: false,
                size: 12,
            }]))
        }
        fn invoke_capability(
            &self,
            identity: ShellIdentity,
            capability: String,
            _: Option<CapabilityResource>,
        ) -> Result<CapabilityResult, AppAccessError> {
            if identity != self.owner {
                return Err(AppAccessError::Denied);
            }
            Ok(match capability.as_str() {
                "com.rumahl.test.run" => CapabilityResult {
                    outcome: CapabilityOutcome::Invoked,
                    result: Some("{\"ran\":true}".into()),
                    browser: None,
                },
                "com.rumahl.test.browser" => CapabilityResult {
                    outcome: CapabilityOutcome::Invoked,
                    result: None,
                    browser: Some(BrowserDelivery {
                        app_id: "com.rumahl.test".into(),
                        installation_id: self.installation.to_string(),
                    }),
                },
                _ => CapabilityResult {
                    outcome: CapabilityOutcome::Denied,
                    result: None,
                    browser: None,
                },
            })
        }
        fn stream_presentation(
            &self,
            identity: ShellIdentity,
            installation: InstallationId,
        ) -> Result<Option<StreamProfile>, AppAccessError> {
            if identity != self.owner || installation != self.installation {
                return Err(AppAccessError::Denied);
            }
            Ok(self.stream.clone())
        }
        fn start_stream(
            &self,
            identity: ShellIdentity,
            installation: InstallationId,
            profile: &StreamProfile,
            previous: Option<&str>,
        ) -> Result<StreamSession, AppAccessError> {
            if identity != self.owner
                || installation != self.installation
                || profile.app_entrypoint != "desktop"
            {
                return Err(AppAccessError::Denied);
            }
            Ok(StreamSession {
                id: previous.map_or_else(
                    || "4485f47e-a1cd-4b7b-a7c2-203086be13f5".into(),
                    str::to_owned,
                ),
                title: "Streamed test".into(),
                guest_chrome: false,
                window_bridge: false,
                subapp_started: false,
            })
        }
    }
    #[test]
    fn import_delegates_to_the_provider() {
        let owner = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let installation = InstallationId::new();
        let access = AppAccess::new(
            Arc::new(Provider {
                owner,
                installation,
                stream: None,
            }),
            &Url::parse("https://localhost:8443").unwrap(),
            &[Url::parse("https://localhost:8443").unwrap()],
            &["apps.localhost".to_owned()],
            None,
        )
        .unwrap();
        let imported = access
            .import_package(
                owner,
                vec![PackageUploadFile {
                    path: "package.json".into(),
                    bytes: b"{}".to_vec(),
                }],
                false,
            )
            .unwrap();
        assert_eq!(imported.installation_id, installation);
        assert_eq!(imported.id, "com.rumahl.test");
    }

    #[test]
    fn frame_sources_allow_port_wildcards_for_known_device_hosts() {
        let owner = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let installation = InstallationId::new();
        let access = AppAccess::new(
            Arc::new(Provider {
                owner,
                installation,
                stream: None,
            }),
            &Url::parse("https://127.0.0.1:8450").unwrap(),
            &[
                Url::parse("https://127.0.0.1:8450").unwrap(),
                Url::parse("https://rumahl.local:8450").unwrap(),
            ],
            &["apps.localhost".to_owned(), "apps.127.0.0.1".to_owned()],
            Some(Arc::new(FixedPorts(installation))),
        )
        .unwrap();
        let sources = access.frame_sources();
        assert!(sources.contains(&"https://*.apps.localhost:8450".to_owned()));
        assert!(sources.contains(&"http://*.apps.localhost:8450".to_owned()));
        assert!(sources.contains(&"https://127.0.0.1:*".to_owned()));
        assert!(sources.contains(&"http://127.0.0.1:*".to_owned()));
        assert!(sources.contains(&"https://rumahl.local:*".to_owned()));
        assert!(sources.contains(&"http://rumahl.local:*".to_owned()));
    }

    #[test]
    fn frame_sources_skip_invalid_wildcards_under_ip_hosts() {
        let owner = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let installation = InstallationId::new();
        let access = AppAccess::new(
            Arc::new(Provider {
                owner,
                installation,
                stream: None,
            }),
            &Url::parse("https://127.0.0.1:8450").unwrap(),
            &[Url::parse("https://127.0.0.1:8450").unwrap()],
            &["apps.localhost".to_owned(), "apps.127.0.0.1".to_owned()],
            None,
        )
        .unwrap();
        assert_eq!(
            access.frame_sources(),
            vec![
                "https://*.apps.localhost:8450",
                "http://*.apps.localhost:8450",
            ]
        );
    }

    #[test]
    fn invoke_capability_delegates_to_the_provider() {
        let owner = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let installation = InstallationId::new();
        let access = AppAccess::new(
            Arc::new(Provider {
                owner,
                installation,
                stream: None,
            }),
            &Url::parse("https://localhost:8443").unwrap(),
            &[Url::parse("https://localhost:8443").unwrap()],
            &["apps.localhost".to_owned()],
            None,
        )
        .unwrap();
        assert_eq!(
            access
                .invoke_capability(owner, "com.rumahl.test.run".into(), None)
                .unwrap(),
            CapabilityResult {
                outcome: CapabilityOutcome::Invoked,
                result: Some("{\"ran\":true}".into()),
                browser: None
            }
        );
        assert_eq!(
            access
                .invoke_capability(owner, "com.rumahl.unknown".into(), None)
                .unwrap(),
            CapabilityResult {
                outcome: CapabilityOutcome::Denied,
                result: None,
                browser: None
            }
        );
        assert_eq!(
            access
                .invoke_capability(owner, "com.rumahl.test.browser".into(), None)
                .unwrap()
                .browser,
            Some(BrowserDelivery {
                app_id: "com.rumahl.test".into(),
                installation_id: installation.to_string()
            })
        );
    }

    #[test]
    fn runtime_control_reports_state_and_denies_other_installations() {
        let owner = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let installation = InstallationId::new();
        let access = AppAccess::new(
            Arc::new(Provider {
                owner,
                installation,
                stream: None,
            }),
            &Url::parse("https://localhost:8443").unwrap(),
            &[Url::parse("https://localhost:8443").unwrap()],
            &["apps.localhost".to_owned()],
            None,
        )
        .unwrap();
        assert_eq!(
            access
                .runtime(
                    owner,
                    "com.rumahl.test",
                    &installation.to_string(),
                    RuntimeAction::Status
                )
                .unwrap(),
            RuntimeState::Running
        );
        assert_eq!(
            access
                .runtime(
                    owner,
                    "com.rumahl.test",
                    &InstallationId::new().to_string(),
                    RuntimeAction::Status
                )
                .unwrap_err(),
            AppAccessError::Denied
        );
    }

    #[test]
    fn uninstall_requires_identity_and_matching_installation() {
        let owner = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let installation = InstallationId::new();
        let access = AppAccess::new(
            Arc::new(Provider {
                owner,
                installation,
                stream: None,
            }),
            &Url::parse("https://localhost:8443").unwrap(),
            &[Url::parse("https://localhost:8443").unwrap()],
            &["apps.localhost".to_owned()],
            None,
        )
        .unwrap();
        access
            .uninstall(owner, "com.rumahl.test", &installation.to_string())
            .unwrap();
        assert_eq!(
            access
                .uninstall(owner, "com.rumahl.test", &InstallationId::new().to_string())
                .unwrap_err(),
            AppAccessError::Denied
        );
        assert_eq!(
            access
                .uninstall(
                    ShellIdentity {
                        session_id: SessionId::new(),
                        ..owner
                    },
                    "com.rumahl.test",
                    &installation.to_string(),
                )
                .unwrap_err(),
            AppAccessError::Denied
        );
    }

    #[test]
    fn leases_bind_host_installation_session_and_expire() {
        let owner = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let installation = InstallationId::new();
        let access = AppAccess::new(
            Arc::new(Provider {
                owner,
                installation,
                stream: None,
            }),
            &Url::parse("https://localhost:8443").unwrap(),
            &[Url::parse("https://localhost:8443").unwrap()],
            &["apps.localhost".to_owned()],
            None,
        )
        .unwrap();
        let launch = access
            .launch(
                owner,
                "com.rumahl.test",
                &installation.to_string(),
                None,
                "localhost:8443",
            )
            .unwrap();
        let LaunchPresentation::Web { lease, frame_url } = &launch.presentation else {
            panic!("web apps launch a web presentation");
        };
        let url = Url::parse(frame_url).unwrap();
        let host = access.authority(installation);
        assert!(access.accepts_host(&host));
        assert!(!access.accepts_host("localhost:8443"));
        assert!(!access.accepts_host(&format!("{host}.evil.test")));
        assert!(access.resource(&host, url.path()).is_ok());
        assert!(access.resource("localhost:8443", url.path()).is_err());
        assert!(
            access
                .resource(&access.authority(InstallationId::new()), url.path())
                .is_err()
        );
        assert!(
            access
                .resource(&host, &format!("/launch/{lease}/../secret.json"))
                .is_err()
        );
        let other = ShellIdentity {
            session_id: SessionId::new(),
            ..owner
        };
        assert!(
            access
                .launch(
                    other,
                    "com.rumahl.test",
                    &installation.to_string(),
                    Some(lease.as_str()),
                    "localhost:8443",
                )
                .is_err()
        );
        assert!(
            access
                .launch(
                    owner,
                    "com.rumahl.test",
                    &InstallationId::new().to_string(),
                    Some(lease.as_str()),
                    "localhost:8443",
                )
                .is_err()
        );
        assert_eq!(
            access
                .launch(
                    owner,
                    "com.rumahl.test",
                    &installation.to_string(),
                    Some(lease.as_str()),
                    "localhost:8443",
                )
                .unwrap()
                .presentation,
            launch.presentation
        );
        let AppHostResponse::Asset(asset) = access.resource(&host, url.path()).unwrap() else {
            panic!("expected a static asset");
        };
        let response = access.asset_response(&host, asset);
        assert_eq!(response.headers()["access-control-allow-origin"], "null");
        assert!(
            !response
                .headers()
                .contains_key("access-control-allow-credentials")
        );
        assert!(
            response.headers()["content-security-policy"]
                .to_str()
                .unwrap()
                .starts_with("sandbox allow-scripts;")
        );
        access
            .leases
            .lock()
            .unwrap()
            .get_mut(lease)
            .unwrap()
            .expires = Instant::now() - Duration::from_secs(1);
        assert!(access.resource(&host, url.path()).is_err());
        assert!(
            access
                .launch(
                    owner,
                    "com.rumahl.test",
                    &installation.to_string(),
                    Some(lease.as_str()),
                    "localhost:8443",
                )
                .is_err()
        );
    }

    #[test]
    fn settings_are_scoped_to_the_installed_app() {
        let owner = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let installation = InstallationId::new();
        let access = AppAccess::new(
            Arc::new(Provider {
                owner,
                installation,
                stream: None,
            }),
            &Url::parse("https://localhost:8443").unwrap(),
            &[Url::parse("https://localhost:8443").unwrap()],
            &["apps.localhost".to_owned()],
            None,
        )
        .unwrap();

        let settings = access
            .settings(owner, "com.rumahl.test", &installation.to_string())
            .unwrap();
        assert_eq!(settings.manifest.len(), 1);
        assert_eq!(settings.manifest[0].key, "server.url");
        assert_eq!(settings.manifest[0].kind, "text");
        assert!(settings.manifest[0].required);

        // Unknown installation or unauthenticated identity is denied.
        assert!(
            access
                .settings(owner, "com.rumahl.test", &InstallationId::new().to_string())
                .is_err()
        );
        assert!(
            access
                .settings(
                    ShellIdentity {
                        session_id: SessionId::new(),
                        ..owner
                    },
                    "com.rumahl.test",
                    &installation.to_string()
                )
                .is_err()
        );
    }
    #[test]
    fn surface_leases_are_bound_to_the_surface_and_app() {
        let owner = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let installation = InstallationId::new();
        let access = AppAccess::new(
            Arc::new(Provider {
                owner,
                installation,
                stream: None,
            }),
            &Url::parse("https://localhost:8443").unwrap(),
            &[Url::parse("https://localhost:8443").unwrap()],
            &["apps.localhost".to_owned()],
            None,
        )
        .unwrap();

        let launch = access
            .launch(
                owner,
                "com.rumahl.test",
                &installation.to_string(),
                None,
                "localhost:8443",
            )
            .unwrap();
        let LaunchPresentation::Web { lease, .. } = &launch.presentation else {
            panic!("web apps launch a web presentation");
        };
        let surface = access
            .surface(
                owner,
                &installation.to_string(),
                "com.rumahl.test.desktop",
                None,
            )
            .unwrap();
        assert_eq!(surface.surface, "com.rumahl.test.desktop");
        assert_eq!(surface.lease.len(), 64);
        assert!(
            surface
                .frame_url
                .ends_with(&format!("/launch/{}/web/surface.html", surface.lease)[..])
        );

        let renewed = access
            .surface(
                owner,
                &installation.to_string(),
                "com.rumahl.test.desktop",
                Some(&surface.lease),
            )
            .unwrap();
        assert_eq!(renewed.lease, surface.lease);

        assert!(
            access
                .surface(
                    owner,
                    &installation.to_string(),
                    "com.rumahl.test.desktop",
                    Some(lease),
                )
                .is_err()
        );
        assert!(
            access
                .surface(
                    owner,
                    &installation.to_string(),
                    "com.rumahl.test.missing",
                    None
                )
                .is_err()
        );
    }

    #[test]
    fn surface_token_resolves_only_on_its_app_origin() {
        let owner = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let installation = InstallationId::new();
        let access = AppAccess::new(
            Arc::new(Provider {
                owner,
                installation,
                stream: None,
            }),
            &Url::parse("https://localhost:8443").unwrap(),
            &[Url::parse("https://localhost:8443").unwrap()],
            &["apps.localhost".to_owned()],
            None,
        )
        .unwrap();
        let surface = access
            .surface(
                owner,
                &installation.to_string(),
                "com.rumahl.test.desktop",
                None,
            )
            .unwrap();
        let authority = format!("{installation}.apps.localhost:8443");
        let AppHostResponse::Asset(asset) = access
            .resource(
                &authority,
                &format!("/launch/{}/web/surface.html", surface.lease),
            )
            .unwrap()
        else {
            panic!("expected a static asset");
        };
        assert_eq!(asset.content_type, "text/html; charset=utf-8");
        assert!(
            access
                .resource(
                    "other.apps.localhost:8443",
                    &format!("/launch/{}/web/surface.html", surface.lease)
                )
                .is_err()
        );
    }

    struct ContainerProvider {
        owner: ShellIdentity,
        installation: InstallationId,
    }
    impl AppProvider for ContainerProvider {
        fn catalog(&self, identity: ShellIdentity) -> Result<Vec<CatalogApp>, AppAccessError> {
            Ok(if identity == self.owner {
                vec![CatalogApp {
                    id: "org.jellyfin.server".into(),
                    installation_id: self.installation,
                    title: "Jellyfin".into(),
                    version: "1.0.0".into(),
                    launchable: true,
                    background: false,
                    capabilities: vec![],
                    system_capabilities: vec![],
                    runtime: "container".into(),
                    lifecycle: "on-demand".into(),
                    connectors: vec![],
                    system: None,
                }]
            } else {
                vec![]
            })
        }
        fn entrypoint(
            &self,
            _: ShellIdentity,
            _: InstallationId,
        ) -> Result<String, AppAccessError> {
            Err(AppAccessError::Denied)
        }
        fn container_endpoint(
            &self,
            identity: ShellIdentity,
            installation: InstallationId,
        ) -> Result<Option<ContainerEndpointInfo>, AppAccessError> {
            Ok(
                (identity == self.owner && installation == self.installation).then_some(
                    ContainerEndpointInfo {
                        path: "/app".into(),
                    },
                ),
            )
        }
        fn start_runtime(
            &self,
            identity: ShellIdentity,
            installation: InstallationId,
        ) -> Result<RuntimeState, AppAccessError> {
            if identity == self.owner && installation == self.installation {
                Ok(RuntimeState::Running)
            } else {
                Err(AppAccessError::Denied)
            }
        }
        fn asset(
            &self,
            _: ShellIdentity,
            _: InstallationId,
            _: &str,
        ) -> Result<AppAsset, AppAccessError> {
            Err(AppAccessError::Denied)
        }
        fn settings(
            &self,
            _: ShellIdentity,
            _: InstallationId,
        ) -> Result<Vec<AppSettingInfo>, AppAccessError> {
            Ok(vec![])
        }
        fn data(
            &self,
            _: ShellIdentity,
            _: InstallationId,
            _: &str,
        ) -> Result<AppData, AppAccessError> {
            Err(AppAccessError::Denied)
        }
    }

    #[test]
    fn container_launch_exchanges_the_token_for_an_app_scoped_cookie() {
        let owner = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let installation = InstallationId::new();
        let access = AppAccess::new(
            Arc::new(ContainerProvider {
                owner,
                installation,
            }),
            &Url::parse("https://localhost:8443").unwrap(),
            &[Url::parse("https://localhost:8443").unwrap()],
            &["apps.localhost".to_owned()],
            None,
        )
        .unwrap();
        let launch = access
            .launch(
                owner,
                "org.jellyfin.server",
                &installation.to_string(),
                None,
                "localhost:8443",
            )
            .unwrap();
        let LaunchPresentation::Web { frame_url, .. } = &launch.presentation else {
            panic!("container apps launch a web presentation");
        };
        let url = Url::parse(frame_url).unwrap();
        let host = access.authority(installation);
        assert!(frame_url.ends_with("/app"));

        let AppHostResponse::ContainerLaunch { location, cookie } =
            access.resource(&host, url.path()).unwrap()
        else {
            panic!("expected a container redirect");
        };
        assert_eq!(location, "/app");
        assert!(cookie.starts_with(&format!("__Host-rumahl_app_{installation}=")));
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("Secure"));
        assert!(access.authorize_container(&host, Some(&cookie)).is_ok());
        assert!(access.authorize_container(&host, None).is_err());
        assert!(
            access
                .authorize_container("other.apps.localhost:8443", Some(&cookie))
                .is_err()
        );
        assert!(
            access
                .resource("other.apps.localhost:8443", url.path())
                .is_err()
        );
    }

    struct FixedPorts(InstallationId);
    impl AppPortProvider for FixedPorts {
        fn ensure_port(&self, _installation: &str) -> Option<u16> {
            Some(30443)
        }
        fn port_for(&self, installation: &str) -> Option<u16> {
            (installation == self.0.to_string()).then_some(30443)
        }
        fn installation_for_port(&self, port: u16) -> Option<String> {
            (port == 30443).then(|| self.0.to_string())
        }
        fn all_ports(&self) -> Vec<u16> {
            vec![30443]
        }
    }

    #[tokio::test]
    async fn html_asset_responses_inject_the_file_picker_bridge() {
        let owner = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let installation = InstallationId::new();
        let access = AppAccess::new(
            Arc::new(Provider {
                owner,
                installation,
                stream: None,
            }),
            &Url::parse("https://localhost:8443").unwrap(),
            &[Url::parse("https://localhost:8443").unwrap()],
            &["apps.localhost".to_owned()],
            None,
        )
        .unwrap();
        let asset = AppAsset {
            bytes: b"<html><head><title>x</title></head><body>ok</body></html>".to_vec(),
            content_type: "text/html; charset=utf-8",
        };
        let response = access.asset_response_for_scheme("app.example", asset, "http");
        let csp = response.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .to_owned();
        assert!(csp.contains("script-src http://app.example 'unsafe-inline'"));
        let body = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let html = std::str::from_utf8(&body).unwrap();
        assert!(html.contains("__rumahlFileBridgeInstalled"));
        assert!(html.contains("</head>"));
    }

    #[test]
    fn http_shell_launches_http_apps_with_non_secure_app_cookie() {
        let owner = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let installation = InstallationId::new();
        let access = AppAccess::new(
            Arc::new(ContainerProvider {
                owner,
                installation,
            }),
            &Url::parse("https://127.0.0.1:8443").unwrap(),
            &[
                Url::parse("https://127.0.0.1:8443").unwrap(),
                Url::parse("http://127.0.0.1").unwrap(),
            ],
            &["apps.127.0.0.1".to_owned()],
            Some(Arc::new(FixedPorts(installation))),
        )
        .unwrap();
        let launch = access
            .launch_with_folders_for_scheme(
                owner,
                "org.jellyfin.server",
                &installation.to_string(),
                None,
                None,
                None,
                "127.0.0.1",
                "http",
            )
            .unwrap();
        let LaunchPresentation::Web { frame_url, .. } = &launch.presentation else {
            panic!("container apps launch a web presentation");
        };
        assert!(frame_url.starts_with("http://127.0.0.1:30443/launch/"));
        let url = Url::parse(frame_url).unwrap();
        let authority = url.host_str().unwrap().to_owned() + ":30443";
        let AppHostResponse::ContainerLaunch { cookie, .. } = access
            .resource_for_scheme(&authority, url.path(), "http")
            .unwrap()
        else {
            panic!("expected a container redirect");
        };
        assert!(cookie.starts_with(&format!("rumahl_app_{installation}=")));
        assert!(!cookie.contains("Secure"));
        assert!(
            access
                .authorize_container_for_scheme(&authority, Some(&cookie), "http")
                .is_ok()
        );
        assert!(
            access
                .authorize_container_for_scheme(&authority, Some(&cookie), "https")
                .is_err()
        );
    }

    #[test]
    fn device_ip_app_host_authorizes_the_same_cookie() {
        let owner = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let installation = InstallationId::new();
        let access = AppAccess::new(
            Arc::new(ContainerProvider {
                owner,
                installation,
            }),
            &Url::parse("https://127.0.0.1:8443").unwrap(),
            &[Url::parse("https://127.0.0.1:8443").unwrap()],
            &["apps.127.0.0.1".to_owned()],
            Some(Arc::new(FixedPorts(installation))),
        )
        .unwrap();
        let launch = access
            .launch(
                owner,
                "org.jellyfin.server",
                &installation.to_string(),
                None,
                "127.0.0.1",
            )
            .unwrap();
        let LaunchPresentation::Web { frame_url, .. } = &launch.presentation else {
            panic!("container apps launch a web presentation");
        };
        let url = Url::parse(frame_url).unwrap();
        let authority = url.host_str().unwrap().to_owned() + ":30443";
        let AppHostResponse::ContainerLaunch { cookie, .. } =
            access.resource(&authority, url.path()).unwrap()
        else {
            panic!("expected a container redirect");
        };
        assert!(
            access
                .authorize_container(&authority, Some(&cookie))
                .is_ok()
        );
        assert!(
            access
                .authorize_container("127.0.0.1:30444", Some(&cookie))
                .is_err()
        );
    }
}
