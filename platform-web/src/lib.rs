//! Local HTTP transport for the shell. TLS termination and socket ownership are
//! deployment concerns; this crate never binds a public TCP listener.

mod admin;
pub use admin::{
    AdminAuditEntry, AdminError, AdminGroup, AdminPolicyAssignment, AdminSession, AdminUser,
    Administration,
};

mod backend;
mod events;
mod host_config;

/// Measures an app's data usage through the privileged host broker. `None`
/// means the broker is not available and the caller may use a local walk.
pub fn app_storage_usage(app_id: &str) -> Option<Result<u64, ()>> {
    crate::host_config::app_storage_usage(app_id)
}

/// Removes an app's private data directory through the privileged host broker.
/// `None` means the broker is unavailable and the caller may remove locally.
pub fn app_data_remove(app_id: &str) -> Option<Result<(), ()>> {
    crate::host_config::app_data_remove(app_id)
}

/// Ask the privileged host broker to merge the platform-owned Linux login
/// records into the live `/etc/passwd`/`shadow`/`group` bind mounts.
pub fn sync_linux_login_accounts() -> bool {
    matches!(
        crate::host_config::request(&serde_json::json!({ "op": "linux-auth-sync" })),
        Ok(value) if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true)
    )
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinuxAccountState {
    pub username: String,
    pub display_name: String,
    pub password_hash: Option<String>,
    pub active: bool,
}

/// Reads the live Linux account database through the root broker. Returns
/// `None` when the broker is absent (development instances) or malformed.
pub fn read_linux_login_accounts() -> Option<Vec<LinuxAccountState>> {
    let value =
        crate::host_config::request(&serde_json::json!({ "op": "linux-auth-state" })).ok()?;
    if value.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
        return None;
    }
    serde_json::from_value(value.get("accounts")?.clone()).ok()
}
mod oidc;
mod sensors;
mod server;
mod setup;
mod ssr;
mod store;
mod store_updates;
mod streams;
mod system_updates;

pub use sensors::{
    DiskDevice, Sensors, Storage, available_bytes, read_disks, read_sensors, read_storage,
    run_disk_test,
};

mod recovery_auth;
pub use recovery_auth::{
    DEFAULT_AUTH_FILE, RECOVERY_COOKIE, RECOVERY_SESSION_SECONDS, RecoveryAuth, RecoveryAuthError,
    auth_file_path_from_env, canonicalize_password, generate_password_file, write_password_file,
};
mod recovery_settings;
mod repair_limiter;
pub use recovery_settings::{
    RecoverySettings, is_disabled as recovery_app_disabled, load as load_recovery_settings,
};

mod theme_policy;

mod recovery_tools;
pub use recovery_tools::{
    read_boot, read_logs, read_network, read_system, recovery_boot, recovery_boot_requested,
    run_network_test,
};

pub use backend::{
    PlatformShellBackend, ShellAuthenticationError, ShellBackend, ShellBackendError, ShellIdentity,
};
pub use events::{InMemoryShellEvents, ShellEventSource};
pub use oidc::OidcGateway;
pub use server::{
    GatewayConfig, GatewayError, GatewayState, WidgetFrameResolver, router, serve, serve_router,
};
pub use setup::{DeviceSetup, SetupAccessibility, SetupError, SetupOutcome, SetupRequest};
mod network_settings;
mod runtime_notifications;
mod stream_files;
mod system_info;
pub use stream_files::{BRIDGE_FILE_MESSAGE_LIMIT, PickerReply, file_error_code};
pub use streams::{
    RegisteredStreamProvider, StreamAccess, StreamDescriptor, StreamEndpoint, StreamEndpointError,
    StreamIntent, StreamProvider, StreamProviderError, StreamWindowEvent, StreamWindowInfo,
};

mod browser_auth;
mod offline;
pub use browser_auth::{BrowserSessions, LoginAccount, SESSION_SECONDS, SessionClientInfo};

mod apps;
pub use apps::{
    AppAccess, AppAccessError, AppAccessScope, AppAsset, AppData, AppDataEntry, AppDependency,
    AppEnvironmentEntry, AppEnvironmentUpdate, AppFileAccess, AppFileAction, AppFileDeny,
    AppFileOutcome, AppGrantInfo, AppGrantState, AppHostResponse, AppLaunch, AppNetworkError,
    AppNetworkOrigin, AppNetworkRequest, AppOperationStage, AppPermissionRequestInfo,
    AppPortProvider, AppProgressReporter, AppProgressUpdate, AppProvider, AppRuntimeEnvEntry,
    AppRuntimeEnvironment, AppServicePort, AppServicePortChange, AppServicePortUpdate,
    AppSettingInfo, AppSettingOptionInfo, AppSettingsInfo, AppStorageInfo, BrowserDelivery,
    CapabilityOutcome, CapabilityResource, CapabilityResult, CatalogApp, ContainerEndpointInfo,
    GrantIssue, GrantValidityChoice, ImportedApp, LaunchPresentation, PackageEncodedFile,
    PackageUploadFile, PreparedNetworkRequest, RuntimeAction, RuntimeState, StreamProfile,
    StreamSession, app_error,
};
mod app_operations;
pub use app_operations::{
    AppOperationFailure, AppOperationKind, AppOperationManager, AppOperationReporter,
    AppOperationSnapshot, AppOperationState, imported_result,
};

mod app_channel;
mod app_network;
pub use app_channel::{
    CHANNEL_PROTOCOL, ChannelAuthenticator, ChannelFiles, ChannelFrame, ChannelTokenStore,
    SocketRuntimeChannel, read_hello, run_connection, serve_channel_listener,
};

mod processes;
pub use processes::{ProcessInfo, ProcessSnapshot, read_processes};

mod preferences;
mod profile;
pub use profile::BrowserProfile;

mod host_files;
pub use host_files::{HostArea, HostEntry, HostError, HostFiles};
mod policy;
pub use policy::{PasswordRules, PolicyEngine};

mod os_mode;
mod terminal;

mod activity_journal;
mod app_grants;
mod app_icons;
mod app_logs;
pub mod app_memory;
mod app_runtime;
pub mod app_storage;
mod platform_config;
pub use platform_config::{PlatformConfig, PlatformConfigEntry, is_display_safe_name};
mod files;
mod weather_warnings;
mod workspace;
