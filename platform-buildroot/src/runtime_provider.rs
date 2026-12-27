use std::error::Error;
use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::net::Ipv4Addr;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rumahl_core::{
    AppId, AppIdentity, AppRuntimeInstallationState, AppRuntimeProvider, AppVersion,
    ContainerCapability, ContainerDevice, ContainerEndpointProtocol, ContainerEnvironment,
    ContainerEnvironmentName, ContainerEnvironmentValue, ContainerHttpEndpoint,
    ContainerImageReference, ContainerNetwork, ContainerPath, ContainerPort, ContainerPortProtocol,
    ContainerService, ContainerSysctl, ContainerUser, ContainerVolume, InstallationId,
    InstalledApp, NativeArtifact, PackagePath, PublisherId, RuntimeDescriptor, RuntimeEndpointId,
    RuntimeEntrypoint, RuntimeEntrypointId, RuntimeEntrypointTarget, RuntimeKind, RuntimeLogLine,
    RuntimeLogPage, RuntimeLogQuery, RuntimeProgressReporter,
};

use crate::runtime_secrets::peer_uid;

const PROTOCOL_MAGIC: &[u8; 4] = b"RRP2";
const OP_PREPARE: u8 = 1;
const OP_ACTIVATE: u8 = 2;
const OP_STATE: u8 = 3;
const OP_DEACTIVATE: u8 = 4;
const OP_REMOVE: u8 = 5;
const OP_ENDPOINT: u8 = 6;
const OP_LOGS: u8 = 7;
const OP_USAGE: u8 = 8;
const OP_PREPARE_PROGRESS: u8 = 9;
const OP_ACTIVATE_PROGRESS: u8 = 10;
const USAGE_RESPONSE_LENGTH: usize = 21;
const STATUS_OK: u8 = 0;
const STATUS_CONFLICT: u8 = 1;
const STATUS_REJECTED: u8 = 2;
const STATUS_PROGRESS: u8 = 3;
const STATE_ABSENT: u8 = 0;
const STATE_PREPARED: u8 = 1;
const STATE_ACTIVE: u8 = 2;
/// Base fields: installation id, app id, publisher id, version, runtime kind,
/// the optional app data directory (`-` when none), network egress, always-on,
/// the optional cgroup v2 memory limit in bytes (`-` when automatic), the
/// JSON-encoded container services (`[]` when none) and the shared service
/// bindings (`[]` when none).
const BASE_SPEC_FIELD_COUNT: usize = 12;
/// Sentinel for "this app has no data directory".
const NO_DATA_DIR: &str = "-";
/// Entrypoint id, kind, target, HTTP protocol, port, path, health path and
/// the optional service id. Fields that do not apply are the [`NO_FIELD`]
/// sentinel.
const ENTRYPOINT_FIELD_COUNT: usize = 8;
const NO_FIELD: &str = "-";
const ID_FIELD_COUNT: u8 = 1;
const MAX_ENTRYPOINTS: usize = 64;
const MAX_FIELD_LENGTH: usize = 16 * 1024;
const MAX_ENDPOINT_FIELD_LENGTH: usize = 64;
const MAX_PROGRESS_DETAIL_LENGTH: usize = 200;
const MAX_REQUEST_LENGTH: usize = 128 * 1024;
pub(crate) const MAX_LOG_TAIL: u16 = 1000;
pub(crate) const MAX_LOG_LINES: usize = 2000;
pub(crate) const MAX_LOG_MESSAGE_BYTES: usize = 4096;
pub(crate) const MAX_LOG_RESPONSE_BYTES: usize = 3 * 1024 * 1024;
const MAX_LOG_BOUND_LENGTH: usize = 64;
const LOG_RESPONSE_HEADER: usize = 12;
const OWNER_ONLY_SOCKET_MODE: u32 = 0o600;
const OWNER_GROUP_SOCKET_MODE: u32 = 0o660;
// A Docker activation can execute 18 sequential commands after a registry
// pull. The pull alone may take up to 15 minutes on a slow connection, so the
// response budget covers the pull plus command timeouts and transport overhead.
const DEFAULT_RESPONSE_TIMEOUT: Duration = Duration::from_secs(1200);
// Receiving a request must not inherit the much longer target-operation budget.
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct UnixAppRuntimeProviderConfig {
    socket_path: PathBuf,
    expected_peer_uid: u32,
    timeout: Duration,
    data_root: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnixAppRuntimeProviderConfigError {
    SocketPathMustBeAbsolute,
    ZeroTimeout,
    DataRootMustBeAbsolute,
}

#[derive(Debug, Clone)]
pub struct UnixAppRuntimeProvider {
    config: UnixAppRuntimeProviderConfig,
}

#[derive(Debug)]
pub enum UnixAppRuntimeProviderError {
    Connect(io::Error),
    ConfigureConnection(io::Error),
    PeerCredentials(io::Error),
    UnexpectedPeerUid { expected: u32, actual: u32 },
    InvalidRequest,
    Write(io::Error),
    Read(io::Error),
    InvalidResponse,
    ConflictingReplay,
    Rejected,
    RejectedWithReason { code: String, detail: String },
}

/// The reachable address of one container endpoint. The host is the
/// container's private bridge IPv4 address; it is never a public interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeEndpointAddress {
    host: Ipv4Addr,
    port: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeEndpointAddressError {
    Invalid,
    NonPrivate,
}

impl RuntimeEndpointAddress {
    pub fn new(host: Ipv4Addr, port: u16) -> Result<Self, RuntimeEndpointAddressError> {
        if port == 0 {
            return Err(RuntimeEndpointAddressError::Invalid);
        }
        if host.is_loopback() || host.is_link_local() || !docker_private(host) {
            return Err(RuntimeEndpointAddressError::NonPrivate);
        }
        Ok(Self { host, port })
    }

    pub fn parse(value: &str) -> Result<Self, RuntimeEndpointAddressError> {
        let (host, port) = value
            .rsplit_once(':')
            .ok_or(RuntimeEndpointAddressError::Invalid)?;
        let host = host
            .parse::<Ipv4Addr>()
            .map_err(|_| RuntimeEndpointAddressError::Invalid)?;
        let port = port
            .parse::<u16>()
            .map_err(|_| RuntimeEndpointAddressError::Invalid)?;
        Self::new(host, port)
    }

    pub fn host(self) -> Ipv4Addr {
        self.host
    }

    pub fn port(self) -> u16 {
        self.port
    }
}

fn docker_private(host: Ipv4Addr) -> bool {
    let octets = host.octets();
    host.is_private() || (octets[0] == 100 && (64..=127).contains(&octets[1]))
}

impl fmt::Display for RuntimeEndpointAddress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}", self.host, self.port)
    }
}

/// Binds one consumer service id to a container of an installed shared service
/// provider app. The runtime supervisor substitutes the consumer's private
/// service with the provider container and connects it to the app network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedServiceBinding {
    service_id: RuntimeEntrypointId,
    provider_installation_id: InstallationId,
    provider_service_id: RuntimeEntrypointId,
}

impl SharedServiceBinding {
    pub fn new(
        service_id: RuntimeEntrypointId,
        provider_installation_id: InstallationId,
        provider_service_id: RuntimeEntrypointId,
    ) -> Self {
        Self {
            service_id,
            provider_installation_id,
            provider_service_id,
        }
    }

    pub fn service_id(&self) -> &RuntimeEntrypointId {
        &self.service_id
    }

    pub fn provider_installation_id(&self) -> InstallationId {
        self.provider_installation_id
    }

    pub fn provider_service_id(&self) -> &RuntimeEntrypointId {
        &self.provider_service_id
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeInstallationSpec {
    identity: AppIdentity,
    version: AppVersion,
    runtime: RuntimeDescriptor,
    /// The app's private data directory, mounted into its container. The
    /// supervisor validates the path before mounting it.
    data_dir: Option<PathBuf>,
    /// Whether the app may initiate outbound network connections. A denied
    /// app gets a per-app internal Docker network with no default route.
    network_egress: bool,
    /// Whether the app is an always-on service. Docker restarts it after a
    /// crash; on-demand apps stay stopped when they exit.
    always_on: bool,
    /// Per-app cgroup memory budget in bytes; zero lets the runtime target use
    /// its backward-compatible fallback.
    memory_limit_bytes: u64,
    /// Consumer services fulfilled by shared provider containers.
    shared_services: Vec<SharedServiceBinding>,
    /// User-configured environment overrides merged over the manifest
    /// environment when the container is created, sorted by name.
    environment: Vec<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeControlTargetOutcome {
    Accepted {
        state: AppRuntimeInstallationState,
        changed: bool,
    },
    Conflict,
    Rejected,
}

/// Structured failure reported by the runtime supervisor over the control
/// channel. Codes are stable; detail is a bounded human-readable cause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeControlErrorDetails {
    pub code: String,
    pub detail: String,
}

impl RuntimeControlErrorDetails {
    pub fn new(code: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            detail: detail.into(),
        }
    }
}

/// Supervisor-side target for the authenticated runtime-control channel.
///
/// Implementations own the actual container or static-web namespace. They
/// must compare the complete [`RuntimeInstallationSpec`] on replays and return
/// [`RuntimeControlTargetOutcome::Conflict`] if the same installation ID is
/// associated with a different specification.
pub trait RuntimeControlTarget {
    type Error: Error + Send + Sync + 'static;

    fn prepare(
        &self,
        spec: RuntimeInstallationSpec,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error>;

    /// Progress-aware preparation used by the streaming control protocol.
    fn prepare_with_progress(
        &self,
        spec: RuntimeInstallationSpec,
        progress: &RuntimeProgressReporter,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        let _ = progress;
        self.prepare(spec)
    }

    fn activate(
        &self,
        spec: RuntimeInstallationSpec,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error>;

    /// Progress-aware activation; reports container start and endpoint wait.
    fn activate_with_progress(
        &self,
        spec: RuntimeInstallationSpec,
        progress: &RuntimeProgressReporter,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        let _ = progress;
        self.activate(spec)
    }

    fn installation_state(
        &self,
        installation_id: InstallationId,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error>;

    fn deactivate(
        &self,
        installation_id: InstallationId,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error>;

    fn remove(
        &self,
        installation_id: InstallationId,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error>;

    /// Returns the private container address for an active or prepared
    /// installation. Implementations that have no routable endpoint return
    /// `None`.
    fn endpoint(
        &self,
        _installation_id: InstallationId,
    ) -> Result<Option<RuntimeEndpointAddress>, Self::Error> {
        Ok(None)
    }

    fn usage(
        &self,
        _installation_id: InstallationId,
    ) -> Result<Option<rumahl_core::RuntimeUsage>, Self::Error> {
        Ok(None)
    }

    /// Reads bounded engine logs for an installation. Targets without log
    /// access return `None`; a container runtime returns an empty page when
    /// the installation has no containers yet.
    fn logs(
        &self,
        _installation_id: InstallationId,
        _query: RuntimeLogQuery,
    ) -> Result<Option<RuntimeLogPage>, Self::Error> {
        Ok(None)
    }

    /// Whether this target has ever prepared this installation. A routing
    /// target uses this to send lifecycle calls to the right runtime after a
    /// supervisor restart, before any in-memory state was rebuilt.
    fn owns_installation(&self, _installation_id: InstallationId) -> bool {
        false
    }

    /// Maps a target error to a stable code and bounded cause for the client.
    fn error_details(&self, error: &Self::Error) -> RuntimeControlErrorDetails {
        let detail = error_chain_text(error);
        RuntimeControlErrorDetails::new("runtime-operation-failed", detail)
    }
}

pub(crate) fn error_chain_text(error: &(dyn Error + 'static)) -> String {
    let mut parts = vec![error.to_string()];
    let mut source = error.source();
    while let Some(cause) = source {
        let text = cause.to_string();
        if !parts.iter().any(|part| part == &text) {
            parts.push(text);
        }
        if parts.len() >= 6 {
            break;
        }
        source = cause.source();
    }
    parts.join(": ").chars().take(1200).collect()
}

#[derive(Debug, Clone)]
pub struct UnixRuntimeControlServerConfig {
    socket_path: PathBuf,
    expected_peer_uid: u32,
    timeout: Duration,
    socket_mode: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnixRuntimeControlServerConfigError {
    SocketPathMustBeAbsolute,
    ZeroTimeout,
    InvalidSocketMode,
}

pub struct UnixRuntimeControlServer<T> {
    config: UnixRuntimeControlServerConfig,
    listener: UnixListener,
    target: T,
}

#[derive(Debug)]
pub enum UnixRuntimeControlServerError {
    Bind(io::Error),
    SetSocketPermissions(io::Error),
    Accept(io::Error),
    ConfigureConnection(io::Error),
    PeerCredentials(io::Error),
    UnexpectedPeerUid { expected: u32, actual: u32 },
    Read(io::Error),
    InvalidRequest,
    Target,
    InvalidTargetOutcome,
    Write(io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RuntimeControlResponse {
    state: AppRuntimeInstallationState,
    changed: bool,
}

enum ParsedRequest {
    Prepare(RuntimeInstallationSpec),
    PrepareProgress(RuntimeInstallationSpec),
    Activate(RuntimeInstallationSpec),
    ActivateProgress(RuntimeInstallationSpec),
    State(InstallationId),
    Deactivate(InstallationId),
    Remove(InstallationId),
    Endpoint(InstallationId),
    Logs(InstallationId, RuntimeLogQuery),
    Usage(InstallationId),
}

impl UnixAppRuntimeProviderConfig {
    pub fn new(
        socket_path: impl Into<PathBuf>,
        expected_peer_uid: u32,
    ) -> Result<Self, UnixAppRuntimeProviderConfigError> {
        Self::with_timeout(socket_path, expected_peer_uid, DEFAULT_RESPONSE_TIMEOUT)
    }

    /// Mounts each container app's private data directory from this root.
    /// The supervisor validates the resolved path before mounting it.
    pub fn with_data_root(
        mut self,
        data_root: impl Into<PathBuf>,
    ) -> Result<Self, UnixAppRuntimeProviderConfigError> {
        let data_root = data_root.into();
        if !data_root.is_absolute() {
            return Err(UnixAppRuntimeProviderConfigError::DataRootMustBeAbsolute);
        }
        self.data_root = Some(data_root);
        Ok(self)
    }

    pub fn with_timeout(
        socket_path: impl Into<PathBuf>,
        expected_peer_uid: u32,
        timeout: Duration,
    ) -> Result<Self, UnixAppRuntimeProviderConfigError> {
        let socket_path = socket_path.into();
        if !socket_path.is_absolute() {
            return Err(UnixAppRuntimeProviderConfigError::SocketPathMustBeAbsolute);
        }
        if timeout.is_zero() {
            return Err(UnixAppRuntimeProviderConfigError::ZeroTimeout);
        }

        Ok(Self {
            socket_path,
            expected_peer_uid,
            timeout,
            data_root: None,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn expected_peer_uid(&self) -> u32 {
        self.expected_peer_uid
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    pub fn data_root(&self) -> Option<&Path> {
        self.data_root.as_deref()
    }
}

impl UnixAppRuntimeProvider {
    pub fn new(config: UnixAppRuntimeProviderConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &UnixAppRuntimeProviderConfig {
        &self.config
    }

    fn open_request(
        &self,
        operation: u8,
        fields: &[Vec<u8>],
    ) -> Result<UnixStream, UnixAppRuntimeProviderError> {
        let request = encode_request(operation, fields)?;
        let mut stream = UnixStream::connect(&self.config.socket_path)
            .map_err(UnixAppRuntimeProviderError::Connect)?;
        stream
            .set_read_timeout(Some(self.config.timeout))
            .map_err(UnixAppRuntimeProviderError::ConfigureConnection)?;
        stream
            .set_write_timeout(Some(self.config.timeout))
            .map_err(UnixAppRuntimeProviderError::ConfigureConnection)?;

        let actual_uid = peer_uid(&stream).map_err(UnixAppRuntimeProviderError::PeerCredentials)?;
        if actual_uid != self.config.expected_peer_uid {
            return Err(UnixAppRuntimeProviderError::UnexpectedPeerUid {
                expected: self.config.expected_peer_uid,
                actual: actual_uid,
            });
        }

        stream
            .write_all(&request)
            .map_err(UnixAppRuntimeProviderError::Write)?;
        stream
            .shutdown(std::net::Shutdown::Write)
            .map_err(UnixAppRuntimeProviderError::Write)?;

        Ok(stream)
    }

    fn exchange(
        &self,
        operation: u8,
        fields: &[Vec<u8>],
    ) -> Result<RuntimeControlResponse, UnixAppRuntimeProviderError> {
        self.exchange_with_progress(operation, fields, None)
    }

    fn exchange_with_progress(
        &self,
        operation: u8,
        fields: &[Vec<u8>],
        progress: Option<&RuntimeProgressReporter>,
    ) -> Result<RuntimeControlResponse, UnixAppRuntimeProviderError> {
        let mut stream = self.open_request(operation, fields)?;
        loop {
            let mut prefix = [0_u8; 5];
            stream
                .read_exact(&mut prefix)
                .map_err(UnixAppRuntimeProviderError::Read)?;
            if &prefix[..PROTOCOL_MAGIC.len()] != PROTOCOL_MAGIC {
                return Err(UnixAppRuntimeProviderError::InvalidResponse);
            }
            if prefix[4] == STATUS_PROGRESS {
                let mut tail = [0_u8; 3];
                stream
                    .read_exact(&mut tail)
                    .map_err(UnixAppRuntimeProviderError::Read)?;
                let percent = tail[0].min(100);
                let length = usize::from(u16::from_be_bytes([tail[1], tail[2]]));
                if length > MAX_PROGRESS_DETAIL_LENGTH {
                    return Err(UnixAppRuntimeProviderError::InvalidResponse);
                }
                let mut detail = vec![0_u8; length];
                if length > 0 {
                    stream
                        .read_exact(&mut detail)
                        .map_err(UnixAppRuntimeProviderError::Read)?;
                }
                if let Some(progress) = progress {
                    let detail = String::from_utf8_lossy(&detail);
                    progress(percent, detail.trim());
                }
                continue;
            }
            let mut tail = [0_u8; 2];
            stream
                .read_exact(&mut tail)
                .map_err(UnixAppRuntimeProviderError::Read)?;
            return match prefix[4] {
                STATUS_OK => Ok(RuntimeControlResponse {
                    state: decode_state(tail[0])
                        .ok_or(UnixAppRuntimeProviderError::InvalidResponse)?,
                    changed: match tail[1] {
                        0 => false,
                        1 => true,
                        _ => return Err(UnixAppRuntimeProviderError::InvalidResponse),
                    },
                }),
                STATUS_CONFLICT => Err(UnixAppRuntimeProviderError::ConflictingReplay),
                STATUS_REJECTED => Err(rejection_error(&mut stream)),
                _ => Err(UnixAppRuntimeProviderError::InvalidResponse),
            };
        }
    }

    fn exchange_spec(
        &self,
        operation: u8,
        app: &InstalledApp,
        flags: RuntimeSpecFlags,
    ) -> Result<RuntimeControlResponse, UnixAppRuntimeProviderError> {
        self.exchange_spec_with_progress(operation, app, flags, None)
    }

    fn exchange_spec_with_progress(
        &self,
        operation: u8,
        app: &InstalledApp,
        flags: RuntimeSpecFlags,
        progress: Option<&RuntimeProgressReporter>,
    ) -> Result<RuntimeControlResponse, UnixAppRuntimeProviderError> {
        self.exchange_with_progress(
            operation,
            &encode_spec_with_shared(
                app,
                self.config.data_root.as_deref(),
                flags.network_egress,
                flags.always_on,
                flags.memory_limit_bytes,
                &flags.shared_services,
                &flags.environment,
                &flags.service_ports,
            )?,
            progress,
        )
    }

    /// Prepares an app with its network and lifecycle flags.
    pub fn prepare_installation_with_flags(
        &self,
        app: &InstalledApp,
        flags: RuntimeSpecFlags,
    ) -> Result<(), UnixAppRuntimeProviderError> {
        self.prepare_with_flags(app, flags)
    }

    /// Activates an app with the same flags used at prepare time. The
    /// supervisor compares the complete spec on replay.
    pub fn activate_installation_with_flags(
        &self,
        app: &InstalledApp,
        flags: RuntimeSpecFlags,
    ) -> Result<(), UnixAppRuntimeProviderError> {
        self.activate_with_flags(app, flags)
    }

    /// Progress-aware preparation. Uses the streaming control operation when a
    /// reporter is available so registry pull and ready-wait progress arrive
    /// live instead of only after the blocking call returns.
    pub fn prepare_installation_with_flags_progress(
        &self,
        app: &InstalledApp,
        flags: RuntimeSpecFlags,
        progress: Option<RuntimeProgressReporter>,
    ) -> Result<(), UnixAppRuntimeProviderError> {
        let (operation, response) = match progress.as_ref() {
            Some(reporter) => (
                OP_PREPARE_PROGRESS,
                self.exchange_spec_with_progress(OP_PREPARE_PROGRESS, app, flags, Some(reporter))?,
            ),
            None => (OP_PREPARE, self.exchange_spec(OP_PREPARE, app, flags)?),
        };
        let _ = operation;
        if !matches!(
            response.state,
            AppRuntimeInstallationState::Prepared | AppRuntimeInstallationState::Active
        ) {
            return Err(UnixAppRuntimeProviderError::InvalidResponse);
        }
        Ok(())
    }

    /// Progress-aware activation, including readiness-wait updates.
    pub fn activate_installation_with_flags_progress(
        &self,
        app: &InstalledApp,
        flags: RuntimeSpecFlags,
        progress: Option<RuntimeProgressReporter>,
    ) -> Result<(), UnixAppRuntimeProviderError> {
        let response = match progress.as_ref() {
            Some(reporter) => {
                self.exchange_spec_with_progress(OP_ACTIVATE_PROGRESS, app, flags, Some(reporter))?
            }
            None => self.exchange_spec(OP_ACTIVATE, app, flags)?,
        };
        if response.state != AppRuntimeInstallationState::Active {
            return Err(UnixAppRuntimeProviderError::InvalidResponse);
        }
        Ok(())
    }

    fn prepare_with_flags(
        &self,
        app: &InstalledApp,
        flags: RuntimeSpecFlags,
    ) -> Result<(), UnixAppRuntimeProviderError> {
        self.prepare_installation_with_flags_progress(app, flags, None)
    }

    fn activate_with_flags(
        &self,
        app: &InstalledApp,
        flags: RuntimeSpecFlags,
    ) -> Result<(), UnixAppRuntimeProviderError> {
        self.activate_installation_with_flags_progress(app, flags, None)
    }

    /// Reads the private container endpoint after activation. Only the
    /// supervisor knows the Docker bridge address.
    pub fn endpoint(
        &self,
        installation_id: &InstallationId,
    ) -> Result<Option<RuntimeEndpointAddress>, UnixAppRuntimeProviderError> {
        self.exchange_endpoint(installation_id)
    }

    fn exchange_endpoint(
        &self,
        installation_id: &InstallationId,
    ) -> Result<Option<RuntimeEndpointAddress>, UnixAppRuntimeProviderError> {
        let request = encode_request(OP_ENDPOINT, &[installation_id.to_string().into_bytes()])?;
        let mut stream = UnixStream::connect(&self.config.socket_path)
            .map_err(UnixAppRuntimeProviderError::Connect)?;
        stream
            .set_read_timeout(Some(self.config.timeout))
            .map_err(UnixAppRuntimeProviderError::ConfigureConnection)?;
        stream
            .set_write_timeout(Some(self.config.timeout))
            .map_err(UnixAppRuntimeProviderError::ConfigureConnection)?;
        let actual_uid = peer_uid(&stream).map_err(UnixAppRuntimeProviderError::PeerCredentials)?;
        if actual_uid != self.config.expected_peer_uid {
            return Err(UnixAppRuntimeProviderError::UnexpectedPeerUid {
                expected: self.config.expected_peer_uid,
                actual: actual_uid,
            });
        }
        stream
            .write_all(&request)
            .map_err(UnixAppRuntimeProviderError::Write)?;
        stream
            .shutdown(std::net::Shutdown::Write)
            .map_err(UnixAppRuntimeProviderError::Write)?;
        let mut header = [0_u8; 8];
        stream
            .read_exact(&mut header)
            .map_err(UnixAppRuntimeProviderError::Read)?;
        if &header[..PROTOCOL_MAGIC.len()] != PROTOCOL_MAGIC {
            return Err(UnixAppRuntimeProviderError::InvalidResponse);
        }
        match header[4] {
            STATUS_OK => {
                let length = usize::from(header[7]);
                if length == 0 || length > MAX_ENDPOINT_FIELD_LENGTH {
                    return Err(UnixAppRuntimeProviderError::InvalidResponse);
                }
                let mut value = vec![0_u8; length];
                stream
                    .read_exact(&mut value)
                    .map_err(UnixAppRuntimeProviderError::Read)?;
                let value = std::str::from_utf8(&value)
                    .map_err(|_| UnixAppRuntimeProviderError::InvalidResponse)?;
                if value == NO_FIELD {
                    Ok(None)
                } else {
                    RuntimeEndpointAddress::parse(value)
                        .map(Some)
                        .map_err(|_| UnixAppRuntimeProviderError::InvalidResponse)
                }
            }
            STATUS_CONFLICT => Err(UnixAppRuntimeProviderError::ConflictingReplay),
            STATUS_REJECTED => Err(rejection_error(&mut stream)),
            _ => Err(UnixAppRuntimeProviderError::InvalidResponse),
        }
    }

    fn exchange_installation(
        &self,
        operation: u8,
        installation_id: &InstallationId,
    ) -> Result<RuntimeControlResponse, UnixAppRuntimeProviderError> {
        self.exchange(operation, &[installation_id.to_string().into_bytes()])
    }

    pub fn usage(
        &self,
        installation_id: &InstallationId,
    ) -> Result<Option<rumahl_core::RuntimeUsage>, UnixAppRuntimeProviderError> {
        let mut stream =
            self.open_request(OP_USAGE, &[installation_id.to_string().into_bytes()])?;
        let mut response = [0_u8; USAGE_RESPONSE_LENGTH];
        stream
            .read_exact(&mut response)
            .map_err(UnixAppRuntimeProviderError::Read)?;
        if &response[..4] != PROTOCOL_MAGIC {
            return Err(UnixAppRuntimeProviderError::InvalidResponse);
        }
        match response[4] {
            STATUS_REJECTED => Ok(None),
            STATUS_OK => {
                let cpu_percent = f64::from_be_bytes(response[5..13].try_into().unwrap());
                let memory_bytes = u64::from_be_bytes(response[13..21].try_into().unwrap());
                if !cpu_percent.is_finite() || cpu_percent < 0.0 {
                    return Err(UnixAppRuntimeProviderError::InvalidResponse);
                }
                Ok(Some(rumahl_core::RuntimeUsage {
                    cpu_percent,
                    memory_bytes,
                }))
            }
            _ => Err(UnixAppRuntimeProviderError::InvalidResponse),
        }
    }

    /// Reads bounded container output from the supervisor.
    pub fn logs(
        &self,
        installation_id: &InstallationId,
        query: &RuntimeLogQuery,
    ) -> Result<RuntimeLogPage, UnixAppRuntimeProviderError> {
        if query.tail == 0 || query.tail > MAX_LOG_TAIL {
            return Err(UnixAppRuntimeProviderError::InvalidRequest);
        }
        if query
            .since
            .as_deref()
            .is_some_and(|value| !valid_log_bound(value))
            || query
                .until
                .as_deref()
                .is_some_and(|value| !valid_log_bound(value))
        {
            return Err(UnixAppRuntimeProviderError::InvalidRequest);
        }
        let fields = vec![
            installation_id.to_string().into_bytes(),
            query.tail.to_string().into_bytes(),
            query
                .since
                .as_deref()
                .unwrap_or(NO_FIELD)
                .as_bytes()
                .to_vec(),
            query
                .until
                .as_deref()
                .unwrap_or(NO_FIELD)
                .as_bytes()
                .to_vec(),
        ];
        let mut stream = self.open_request(OP_LOGS, &fields)?;
        let mut header = [0_u8; LOG_RESPONSE_HEADER];
        stream
            .read_exact(&mut header)
            .map_err(UnixAppRuntimeProviderError::Read)?;
        if &header[..PROTOCOL_MAGIC.len()] != PROTOCOL_MAGIC {
            return Err(UnixAppRuntimeProviderError::InvalidResponse);
        }
        match header[4] {
            STATUS_OK => {
                if header[5] != 0 || header[6] != 0 || header[7] != 0 {
                    return Err(UnixAppRuntimeProviderError::InvalidResponse);
                }
                let length =
                    u32::from_be_bytes([header[8], header[9], header[10], header[11]]) as usize;
                if length == 0 || length > MAX_LOG_RESPONSE_BYTES {
                    return Err(UnixAppRuntimeProviderError::InvalidResponse);
                }
                let mut payload = vec![0_u8; length];
                stream
                    .read_exact(&mut payload)
                    .map_err(UnixAppRuntimeProviderError::Read)?;
                decode_log_page(&payload)
            }
            STATUS_CONFLICT => Err(UnixAppRuntimeProviderError::ConflictingReplay),
            STATUS_REJECTED => Err(rejection_error(&mut stream)),
            _ => Err(UnixAppRuntimeProviderError::InvalidResponse),
        }
    }
}

impl AppRuntimeProvider for UnixAppRuntimeProvider {
    type Error = UnixAppRuntimeProviderError;

    fn prepare_installation(&self, app: &InstalledApp) -> Result<(), Self::Error> {
        self.prepare_with_flags(app, RuntimeSpecFlags::default())
    }

    fn prepare_installation_with_progress(
        &self,
        app: &InstalledApp,
        progress: &RuntimeProgressReporter,
    ) -> Result<(), Self::Error> {
        self.prepare_installation_with_flags_progress(
            app,
            RuntimeSpecFlags::default(),
            Some(progress.clone()),
        )
    }

    fn activate_installation(&self, app: &InstalledApp) -> Result<(), Self::Error> {
        self.activate_with_flags(app, RuntimeSpecFlags::default())
    }

    fn activate_installation_with_progress(
        &self,
        app: &InstalledApp,
        progress: &RuntimeProgressReporter,
    ) -> Result<(), Self::Error> {
        self.activate_installation_with_flags_progress(
            app,
            RuntimeSpecFlags::default(),
            Some(progress.clone()),
        )
    }

    fn installation_state(
        &self,
        installation_id: &InstallationId,
    ) -> Result<AppRuntimeInstallationState, Self::Error> {
        let response = self.exchange_installation(OP_STATE, installation_id)?;
        if response.changed {
            return Err(UnixAppRuntimeProviderError::InvalidResponse);
        }
        Ok(response.state)
    }

    fn deactivate_installation(
        &self,
        installation_id: &InstallationId,
    ) -> Result<bool, Self::Error> {
        let response = self.exchange_installation(OP_DEACTIVATE, installation_id)?;
        if response.state == AppRuntimeInstallationState::Active {
            return Err(UnixAppRuntimeProviderError::InvalidResponse);
        }
        Ok(response.changed)
    }

    fn remove_installation(&self, installation_id: &InstallationId) -> Result<bool, Self::Error> {
        let response = self.exchange_installation(OP_REMOVE, installation_id)?;
        if response.state != AppRuntimeInstallationState::Absent {
            return Err(UnixAppRuntimeProviderError::InvalidResponse);
        }
        Ok(response.changed)
    }

    fn logs(
        &self,
        installation_id: &InstallationId,
        query: &RuntimeLogQuery,
    ) -> Result<Option<RuntimeLogPage>, Self::Error> {
        self.logs(installation_id, query).map(Some)
    }
}

impl RuntimeInstallationSpec {
    pub fn new(identity: AppIdentity, version: AppVersion, runtime: RuntimeDescriptor) -> Self {
        Self {
            identity,
            version,
            runtime,
            data_dir: None,
            network_egress: false,
            always_on: false,
            memory_limit_bytes: 0,
            shared_services: Vec::new(),
            environment: Vec::new(),
        }
    }

    /// Attaches the app's private data directory to the runtime spec.
    pub fn with_data_dir(mut self, data_dir: impl Into<PathBuf>) -> Self {
        self.data_dir = Some(data_dir.into());
        self
    }

    pub fn with_network_egress(mut self, allowed: bool) -> Self {
        self.network_egress = allowed;
        self
    }

    pub fn with_always_on(mut self, always_on: bool) -> Self {
        self.always_on = always_on;
        self
    }

    pub fn with_memory_limit(mut self, memory_limit_bytes: u64) -> Self {
        self.memory_limit_bytes = memory_limit_bytes;
        self
    }

    pub fn with_shared_services(mut self, shared_services: Vec<SharedServiceBinding>) -> Self {
        self.shared_services = shared_services;
        self
    }

    pub fn with_environment_overrides(mut self, environment: Vec<(String, String)>) -> Self {
        self.environment = environment;
        self
    }

    pub fn shared_services(&self) -> &[SharedServiceBinding] {
        &self.shared_services
    }

    pub fn environment(&self) -> &[(String, String)] {
        &self.environment
    }

    pub fn data_dir(&self) -> Option<&Path> {
        self.data_dir.as_deref()
    }

    pub fn network_egress(&self) -> bool {
        self.network_egress
    }

    pub fn always_on(&self) -> bool {
        self.always_on
    }

    pub fn memory_limit_bytes(&self) -> u64 {
        self.memory_limit_bytes
    }

    pub fn identity(&self) -> &AppIdentity {
        &self.identity
    }

    pub fn version(&self) -> AppVersion {
        self.version
    }

    pub fn runtime(&self) -> &RuntimeDescriptor {
        &self.runtime
    }
}

impl UnixRuntimeControlServerConfig {
    pub fn new(
        socket_path: impl Into<PathBuf>,
        expected_peer_uid: u32,
    ) -> Result<Self, UnixRuntimeControlServerConfigError> {
        Self::with_timeout(socket_path, expected_peer_uid, DEFAULT_REQUEST_TIMEOUT)
    }

    pub fn with_timeout(
        socket_path: impl Into<PathBuf>,
        expected_peer_uid: u32,
        timeout: Duration,
    ) -> Result<Self, UnixRuntimeControlServerConfigError> {
        let socket_path = socket_path.into();
        if !socket_path.is_absolute() {
            return Err(UnixRuntimeControlServerConfigError::SocketPathMustBeAbsolute);
        }
        if timeout.is_zero() {
            return Err(UnixRuntimeControlServerConfigError::ZeroTimeout);
        }

        Ok(Self {
            socket_path,
            expected_peer_uid,
            timeout,
            socket_mode: OWNER_ONLY_SOCKET_MODE,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn expected_peer_uid(&self) -> u32 {
        self.expected_peer_uid
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// Allows a service manager to grant one trusted group access while peer
    /// credentials still authenticate the exact platform UID.
    pub fn with_socket_mode(
        mut self,
        socket_mode: u32,
    ) -> Result<Self, UnixRuntimeControlServerConfigError> {
        if !matches!(
            socket_mode,
            OWNER_ONLY_SOCKET_MODE | OWNER_GROUP_SOCKET_MODE
        ) {
            return Err(UnixRuntimeControlServerConfigError::InvalidSocketMode);
        }
        self.socket_mode = socket_mode;
        Ok(self)
    }

    pub fn socket_mode(&self) -> u32 {
        self.socket_mode
    }
}

impl<T> UnixRuntimeControlServer<T>
where
    T: RuntimeControlTarget,
{
    /// Binds a new owner-only socket without removing an existing path.
    pub fn bind(
        config: UnixRuntimeControlServerConfig,
        target: T,
    ) -> Result<Self, UnixRuntimeControlServerError> {
        let listener =
            UnixListener::bind(&config.socket_path).map_err(UnixRuntimeControlServerError::Bind)?;
        if let Err(error) = fs::set_permissions(
            &config.socket_path,
            fs::Permissions::from_mode(config.socket_mode),
        ) {
            drop(listener);
            let _ = fs::remove_file(&config.socket_path);
            return Err(UnixRuntimeControlServerError::SetSocketPermissions(error));
        }

        Ok(Self {
            config,
            listener,
            target,
        })
    }

    pub fn config(&self) -> &UnixRuntimeControlServerConfig {
        &self.config
    }

    pub fn target(&self) -> &T {
        &self.target
    }

    /// Accepts and handles one authenticated control request.
    pub fn serve_once(&self) -> Result<(), UnixRuntimeControlServerError> {
        let (mut stream, _) = self
            .listener
            .accept()
            .map_err(UnixRuntimeControlServerError::Accept)?;
        stream
            .set_read_timeout(Some(self.config.timeout))
            .map_err(UnixRuntimeControlServerError::ConfigureConnection)?;
        stream
            .set_write_timeout(Some(self.config.timeout))
            .map_err(UnixRuntimeControlServerError::ConfigureConnection)?;

        let actual_uid =
            peer_uid(&stream).map_err(UnixRuntimeControlServerError::PeerCredentials)?;
        if actual_uid != self.config.expected_peer_uid {
            return Err(UnixRuntimeControlServerError::UnexpectedPeerUid {
                expected: self.config.expected_peer_uid,
                actual: actual_uid,
            });
        }

        let request = match parse_request(&mut stream) {
            Ok(request) => request,
            Err(error) => {
                write_response(&mut stream, RuntimeControlTargetOutcome::Rejected)
                    .map_err(UnixRuntimeControlServerError::Write)?;
                return Err(error);
            }
        };
        let operation = request.operation();

        if let ParsedRequest::Endpoint(installation_id) = request {
            return match self.target.endpoint(installation_id) {
                Ok(address) => write_endpoint_response(&mut stream, address.as_ref())
                    .map_err(UnixRuntimeControlServerError::Write),
                Err(_) => {
                    write_response(&mut stream, RuntimeControlTargetOutcome::Rejected)
                        .map_err(UnixRuntimeControlServerError::Write)?;
                    Err(UnixRuntimeControlServerError::Target)
                }
            };
        }
        if let ParsedRequest::Usage(installation_id) = request {
            let usage = self.target.usage(installation_id);
            let mut response = [0_u8; USAGE_RESPONSE_LENGTH];
            response[..4].copy_from_slice(PROTOCOL_MAGIC);
            response[4] = STATUS_REJECTED;
            if let Ok(Some(value)) = &usage {
                response[4] = STATUS_OK;
                response[5..13].copy_from_slice(&value.cpu_percent.to_be_bytes());
                response[13..21].copy_from_slice(&value.memory_bytes.to_be_bytes());
            }
            stream
                .write_all(&response)
                .map_err(UnixRuntimeControlServerError::Write)?;
            return usage
                .map(|_| ())
                .map_err(|_| UnixRuntimeControlServerError::Target);
        }
        if let ParsedRequest::Logs(installation_id, query) = request {
            return match self.target.logs(installation_id, query) {
                Ok(page) => write_logs_response(&mut stream, page.as_ref())
                    .map_err(UnixRuntimeControlServerError::Write),
                Err(_) => {
                    write_logs_response(&mut stream, None)
                        .map_err(UnixRuntimeControlServerError::Write)?;
                    Err(UnixRuntimeControlServerError::Target)
                }
            };
        }

        let outcome = match request {
            ParsedRequest::Prepare(spec) => self.target.prepare(spec),
            ParsedRequest::PrepareProgress(spec) => {
                let progress = progress_reporter(&stream)?;
                self.target.prepare_with_progress(spec, &progress)
            }
            ParsedRequest::Activate(spec) => self.target.activate(spec),
            ParsedRequest::ActivateProgress(spec) => {
                let progress = progress_reporter(&stream)?;
                self.target.activate_with_progress(spec, &progress)
            }
            ParsedRequest::State(installation_id) => {
                self.target.installation_state(installation_id)
            }
            ParsedRequest::Deactivate(installation_id) => self.target.deactivate(installation_id),
            ParsedRequest::Remove(installation_id) => self.target.remove(installation_id),
            ParsedRequest::Endpoint(_) | ParsedRequest::Logs(_, _) | ParsedRequest::Usage(_) => {
                unreachable!("diagnostic operations are handled above")
            }
        };

        match outcome {
            Ok(outcome) => {
                if !target_outcome_is_valid(operation, &outcome) {
                    write_response(&mut stream, RuntimeControlTargetOutcome::Rejected)
                        .map_err(UnixRuntimeControlServerError::Write)?;
                    return Err(UnixRuntimeControlServerError::InvalidTargetOutcome);
                }
                write_response(&mut stream, outcome).map_err(UnixRuntimeControlServerError::Write)
            }
            Err(error) => {
                let details = self.target.error_details(&error);
                write_error_response(&mut stream, &details)
                    .map_err(UnixRuntimeControlServerError::Write)?;
                Err(UnixRuntimeControlServerError::Target)
            }
        }
    }
}

impl ParsedRequest {
    fn operation(&self) -> u8 {
        match self {
            Self::Prepare(_) => OP_PREPARE,
            Self::PrepareProgress(_) => OP_PREPARE_PROGRESS,
            Self::Activate(_) => OP_ACTIVATE,
            Self::ActivateProgress(_) => OP_ACTIVATE_PROGRESS,
            Self::State(_) => OP_STATE,
            Self::Deactivate(_) => OP_DEACTIVATE,
            Self::Remove(_) => OP_REMOVE,
            Self::Endpoint(_) => OP_ENDPOINT,
            Self::Logs(_, _) => OP_LOGS,
            Self::Usage(_) => OP_USAGE,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuntimeSpecFlags {
    pub network_egress: bool,
    pub always_on: bool,
    /// Per-app cgroup memory budget in bytes; zero keeps the runtime default.
    pub memory_limit_bytes: u64,
    /// Consumer services fulfilled by shared provider containers.
    pub shared_services: Vec<SharedServiceBinding>,
    /// User-configured environment overrides, sorted by name.
    pub environment: Vec<(String, String)>,
    /// Effective host ports selected by the OS for declared service ports,
    /// keyed by `serviceId:containerPort`.
    pub service_ports: Vec<(String, u16)>,
}

#[cfg(test)]
fn encode_spec(
    app: &InstalledApp,
    data_root: Option<&Path>,
    network_egress: bool,
    always_on: bool,
    memory_limit_bytes: u64,
) -> Result<Vec<Vec<u8>>, UnixAppRuntimeProviderError> {
    encode_spec_with_shared(
        app,
        data_root,
        network_egress,
        always_on,
        memory_limit_bytes,
        &[],
        &[],
        &[],
    )
}

#[allow(clippy::too_many_arguments)]
fn encode_spec_with_shared(
    app: &InstalledApp,
    data_root: Option<&Path>,
    network_egress: bool,
    always_on: bool,
    memory_limit_bytes: u64,
    shared_services: &[SharedServiceBinding],
    environment: &[(String, String)],
    service_ports: &[(String, u16)],
) -> Result<Vec<Vec<u8>>, UnixAppRuntimeProviderError> {
    let runtime = app.manifest().runtime();
    if runtime.entrypoints().len() > MAX_ENTRYPOINTS {
        return Err(UnixAppRuntimeProviderError::InvalidRequest);
    }
    if shared_services.len() > runtime.services().len() {
        return Err(UnixAppRuntimeProviderError::InvalidRequest);
    }

    let mut fields = Vec::with_capacity(
        BASE_SPEC_FIELD_COUNT + runtime.entrypoints().len() * ENTRYPOINT_FIELD_COUNT,
    );
    fields.push(app.installation_id().to_string().into_bytes());
    fields.push(app.identity().app_id().as_str().as_bytes().to_vec());
    fields.push(app.identity().publisher_id().as_str().as_bytes().to_vec());
    fields.push(app.manifest().version().to_string().into_bytes());
    fields.push(runtime_kind_name(runtime.kind()).as_bytes().to_vec());
    match data_root {
        Some(root) => fields.push(
            root.join(app.identity().app_id().as_str())
                .to_string_lossy()
                .into_owned()
                .into_bytes(),
        ),
        None => fields.push(NO_DATA_DIR.as_bytes().to_vec()),
    }
    fields.push(if network_egress {
        b"1".to_vec()
    } else {
        b"0".to_vec()
    });
    fields.push(if always_on {
        b"1".to_vec()
    } else {
        b"0".to_vec()
    });
    fields.push(if memory_limit_bytes == 0 {
        NO_FIELD.as_bytes().to_vec()
    } else {
        memory_limit_bytes.to_string().into_bytes()
    });
    fields.push(encode_services(runtime, service_ports)?);
    let shared = shared_services
        .iter()
        .map(|binding| {
            serde_json::json!({
                "service": binding.service_id.as_str(),
                "providerInstallation": binding.provider_installation_id.to_string(),
                "providerService": binding.provider_service_id.as_str(),
            })
        })
        .collect::<Vec<_>>();
    fields.push(
        serde_json::to_vec(&shared).map_err(|_| UnixAppRuntimeProviderError::InvalidRequest)?,
    );
    let environment = environment
        .iter()
        .map(|(name, value)| {
            serde_json::json!({
                "name": name,
                "value": value,
            })
        })
        .collect::<Vec<_>>();
    fields.push(
        serde_json::to_vec(&environment)
            .map_err(|_| UnixAppRuntimeProviderError::InvalidRequest)?,
    );

    for entrypoint in runtime.entrypoints() {
        fields.push(entrypoint.id().as_str().as_bytes().to_vec());
        let (kind, target) = match entrypoint.target() {
            RuntimeEntrypointTarget::WebAsset(path) => ("web-asset", path.as_str()),
            RuntimeEntrypointTarget::ContainerArtifact(path) => {
                ("container-artifact", path.as_str())
            }
            RuntimeEntrypointTarget::Endpoint(endpoint) => ("endpoint", endpoint.id().as_str()),
            RuntimeEntrypointTarget::NativeArtifact(artifact) => {
                ("native-artifact", artifact.path().as_str())
            }
        };
        fields.push(kind.as_bytes().to_vec());
        fields.push(target.as_bytes().to_vec());
        if let Some(artifact) = entrypoint.target().native_artifact() {
            fields.push(artifact.abi().as_bytes().to_vec());
            for _ in 0..3 {
                fields.push(NO_FIELD.as_bytes().to_vec());
            }
        } else {
            match entrypoint.target().http_endpoint() {
                Some(http) => {
                    fields.push(http.protocol().as_str().as_bytes().to_vec());
                    fields.push(http.port().to_string().into_bytes());
                    fields.push(http.path().as_bytes().to_vec());
                    fields.push(http.health_path().unwrap_or(NO_FIELD).as_bytes().to_vec());
                }
                None => {
                    for _ in 0..4 {
                        fields.push(NO_FIELD.as_bytes().to_vec());
                    }
                }
            }
        }
        fields.push(
            entrypoint
                .target()
                .endpoint()
                .and_then(|endpoint| endpoint.service())
                .map(|service| service.as_str())
                .unwrap_or(NO_FIELD)
                .as_bytes()
                .to_vec(),
        );
    }

    Ok(fields)
}

fn encode_services(
    runtime: &RuntimeDescriptor,
    service_ports: &[(String, u16)],
) -> Result<Vec<u8>, UnixAppRuntimeProviderError> {
    if !runtime.has_services() {
        return Ok(b"[]".to_vec());
    }
    for (key, port) in service_ports {
        if key.is_empty() || *port == 0 || key.len() > 160 {
            return Err(UnixAppRuntimeProviderError::InvalidRequest);
        }
    }
    let service_ports: std::collections::HashMap<&str, u16> = service_ports
        .iter()
        .map(|(key, port)| (key.as_str(), *port))
        .collect();
    let services = runtime
        .services()
        .iter()
        .map(|service| {
            serde_json::json!({
                "id": service.id().as_str(),
                "image": service.image().as_str(),
                "serviceKind": service.service_kind().map(|kind| kind.as_str()),
                "sharing": service.sharing().as_str(),
                "minVersion": service.min_version().map(ToString::to_string),
                "fixedVersion": service.fixed_version().map(ToString::to_string),
                "sharingEnv": service.sharing_env().map(|env| serde_json::json!({
                    "host": env.host().map(|name| name.as_str()),
                    "port": env.port().map(|name| name.as_str()),
                    "database": env.database().map(|name| name.as_str()),
                    "user": env.user().map(|name| name.as_str()),
                    "password": env.password().map(|name| name.as_str()),
                })),
                "environment": service
                    .environment()
                    .iter()
                    .map(|entry| match entry.value() {
                        ContainerEnvironmentValue::Plain(value) => serde_json::json!({
                            "name": entry.name().as_str(),
                            "value": value,
                        }),
                        ContainerEnvironmentValue::Secret(secret) => serde_json::json!({
                            "name": entry.name().as_str(),
                            "secret": secret.as_str(),
                        }),
                    })
                    .collect::<Vec<_>>(),
                "volumes": service
                    .volumes()
                    .iter()
                    .map(|volume| serde_json::json!({
                        "name": volume.name().as_str(),
                        "path": volume.path().as_str(),
                        "readOnly": volume.read_only(),
                    }))
                    .collect::<Vec<_>>(),
                "dependsOn": service
                    .depends_on()
                    .iter()
                    .map(|dependency| dependency.as_str())
                    .collect::<Vec<_>>(),
                "ports": service
                    .ports()
                    .iter()
                    .map(|port| {
                        let mapping = format!("{}:{}", service.id().as_str(), port.container());
                        let host = service_ports
                            .get(mapping.as_str())
                            .copied()
                            .unwrap_or(port.host());
                        serde_json::json!({
                            "container": port.container(),
                            "host": host,
                            "protocol": port.protocol().as_str(),
                        })
                    })
                    .collect::<Vec<_>>(),
                "capabilities": service
                    .capabilities()
                    .iter()
                    .map(|capability| capability.as_str())
                    .collect::<Vec<_>>(),
                "devices": service
                    .devices()
                    .iter()
                    .map(|device| device.as_path())
                    .collect::<Vec<_>>(),
                "sysctls": service
                    .sysctls()
                    .iter()
                    .map(|sysctl| serde_json::json!({
                        "name": sysctl.name(),
                        "value": sysctl.value(),
                    }))
                    .collect::<Vec<_>>(),
                "network": service.network().as_str(),
                "user": service.user().as_str(),
                "readOnlyRootfs": service.read_only_rootfs(),
                "command": service.command(),
            })
        })
        .collect::<Vec<_>>();
    serde_json::to_vec(&services).map_err(|_| UnixAppRuntimeProviderError::InvalidRequest)
}

fn encode_request(
    operation: u8,
    fields: &[Vec<u8>],
) -> Result<Vec<u8>, UnixAppRuntimeProviderError> {
    let field_count =
        u16::try_from(fields.len()).map_err(|_| UnixAppRuntimeProviderError::InvalidRequest)?;
    let mut request = Vec::new();
    request.extend_from_slice(PROTOCOL_MAGIC);
    request.push(operation);
    request.extend_from_slice(&field_count.to_be_bytes());

    for field in fields {
        if field.is_empty() || field.len() > MAX_FIELD_LENGTH {
            return Err(UnixAppRuntimeProviderError::InvalidRequest);
        }
        let length =
            u32::try_from(field.len()).map_err(|_| UnixAppRuntimeProviderError::InvalidRequest)?;
        request.extend_from_slice(&length.to_be_bytes());
        request.extend_from_slice(field);
        if request.len() > MAX_REQUEST_LENGTH {
            return Err(UnixAppRuntimeProviderError::InvalidRequest);
        }
    }

    Ok(request)
}

fn parse_request(stream: &mut UnixStream) -> Result<ParsedRequest, UnixRuntimeControlServerError> {
    let mut header = [0_u8; 7];
    stream
        .read_exact(&mut header)
        .map_err(UnixRuntimeControlServerError::Read)?;
    if &header[..4] != PROTOCOL_MAGIC {
        return Err(UnixRuntimeControlServerError::InvalidRequest);
    }

    let operation = header[4];
    let field_count = usize::from(u16::from_be_bytes([header[5], header[6]]));
    match operation {
        OP_PREPARE | OP_ACTIVATE | OP_PREPARE_PROGRESS | OP_ACTIVATE_PROGRESS => {
            if field_count < BASE_SPEC_FIELD_COUNT
                || !(field_count - BASE_SPEC_FIELD_COUNT).is_multiple_of(ENTRYPOINT_FIELD_COUNT)
                || (field_count - BASE_SPEC_FIELD_COUNT) / ENTRYPOINT_FIELD_COUNT > MAX_ENTRYPOINTS
            {
                return Err(UnixRuntimeControlServerError::InvalidRequest);
            }
        }
        OP_STATE | OP_DEACTIVATE | OP_REMOVE | OP_ENDPOINT | OP_USAGE => {
            if field_count != usize::from(ID_FIELD_COUNT) {
                return Err(UnixRuntimeControlServerError::InvalidRequest);
            }
        }
        OP_LOGS => {
            if field_count != 4 {
                return Err(UnixRuntimeControlServerError::InvalidRequest);
            }
        }
        _ => return Err(UnixRuntimeControlServerError::InvalidRequest),
    }

    let mut total_length = header.len();
    let mut fields = Vec::with_capacity(field_count);
    for _ in 0..field_count {
        let mut length_bytes = [0_u8; 4];
        stream
            .read_exact(&mut length_bytes)
            .map_err(UnixRuntimeControlServerError::Read)?;
        let length = usize::try_from(u32::from_be_bytes(length_bytes))
            .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
        total_length = total_length
            .checked_add(length_bytes.len())
            .and_then(|length_so_far| length_so_far.checked_add(length))
            .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
        if length == 0 || length > MAX_FIELD_LENGTH || total_length > MAX_REQUEST_LENGTH {
            return Err(UnixRuntimeControlServerError::InvalidRequest);
        }

        let mut field = vec![0_u8; length];
        stream
            .read_exact(&mut field)
            .map_err(UnixRuntimeControlServerError::Read)?;
        fields.push(field);
    }

    let mut trailing = [0_u8; 1];
    match stream.read(&mut trailing) {
        Ok(0) => {}
        Ok(_) => return Err(UnixRuntimeControlServerError::InvalidRequest),
        Err(error) => return Err(UnixRuntimeControlServerError::Read(error)),
    }

    match operation {
        OP_PREPARE => parse_spec(&fields).map(ParsedRequest::Prepare),
        OP_PREPARE_PROGRESS => parse_spec(&fields).map(ParsedRequest::PrepareProgress),
        OP_ACTIVATE => parse_spec(&fields).map(ParsedRequest::Activate),
        OP_ACTIVATE_PROGRESS => parse_spec(&fields).map(ParsedRequest::ActivateProgress),
        OP_STATE => parse_installation_id(&fields).map(ParsedRequest::State),
        OP_DEACTIVATE => parse_installation_id(&fields).map(ParsedRequest::Deactivate),
        OP_REMOVE => parse_installation_id(&fields).map(ParsedRequest::Remove),
        OP_ENDPOINT => parse_installation_id(&fields).map(ParsedRequest::Endpoint),
        OP_USAGE => parse_installation_id(&fields).map(ParsedRequest::Usage),
        OP_LOGS => parse_logs_request(&fields).map(|(id, query)| ParsedRequest::Logs(id, query)),
        _ => unreachable!("operation was validated above"),
    }
}

fn valid_log_bound(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_LOG_BOUND_LENGTH
        && value.bytes().all(|byte| {
            byte.is_ascii_digit() || matches!(byte, b'-' | b':' | b'.' | b'T' | b'Z' | b'+')
        })
}

fn parse_logs_request(
    fields: &[Vec<u8>],
) -> Result<(InstallationId, RuntimeLogQuery), UnixRuntimeControlServerError> {
    let installation_id = parse_installation_id(&fields[..1])?;
    let tail = field_as_str(&fields[1])?
        .parse::<u16>()
        .ok()
        .filter(|tail| *tail > 0 && *tail <= MAX_LOG_TAIL)
        .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
    let since = match field_as_str(&fields[2])? {
        NO_FIELD => None,
        value if valid_log_bound(value) => Some(value.to_owned()),
        _ => return Err(UnixRuntimeControlServerError::InvalidRequest),
    };
    let until = match field_as_str(&fields[3])? {
        NO_FIELD => None,
        value if valid_log_bound(value) => Some(value.to_owned()),
        _ => return Err(UnixRuntimeControlServerError::InvalidRequest),
    };
    Ok((installation_id, RuntimeLogQuery { tail, since, until }))
}

fn parse_spec(
    fields: &[Vec<u8>],
) -> Result<RuntimeInstallationSpec, UnixRuntimeControlServerError> {
    let installation_id = InstallationId::parse(field_as_str(&fields[0])?)
        .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
    let app_id = AppId::parse(field_as_str(&fields[1])?)
        .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
    let publisher_id = PublisherId::parse(field_as_str(&fields[2])?)
        .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
    let version = AppVersion::parse(field_as_str(&fields[3])?)
        .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
    let kind = parse_runtime_kind(field_as_str(&fields[4])?)?;
    let data_dir = match field_as_str(&fields[5])? {
        NO_DATA_DIR => None,
        path if path.starts_with('/') => Some(PathBuf::from(path)),
        _ => return Err(UnixRuntimeControlServerError::InvalidRequest),
    };
    let network_egress = match field_as_str(&fields[6])? {
        "1" => true,
        "0" => false,
        _ => return Err(UnixRuntimeControlServerError::InvalidRequest),
    };
    let always_on = match field_as_str(&fields[7])? {
        "1" => true,
        "0" => false,
        _ => return Err(UnixRuntimeControlServerError::InvalidRequest),
    };
    let memory_limit_bytes = match field_as_str(&fields[8])? {
        NO_FIELD => 0,
        value => value
            .parse::<u64>()
            .ok()
            .filter(|bytes| *bytes >= 64 * 1024 * 1024 && *bytes <= 1024 * 1024 * 1024 * 1024)
            .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
    };
    let mut runtime = RuntimeDescriptor::new(kind);

    for service in parse_services(field_as_str(&fields[9])?)? {
        runtime
            .add_service(service)
            .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
    }

    let shared_services = parse_shared_services(field_as_str(&fields[10])?)?;
    let mut seen_shared = std::collections::HashSet::new();
    for binding in &shared_services {
        if binding.provider_installation_id == installation_id
            || runtime.service(&binding.service_id).is_none()
            || !seen_shared.insert(binding.service_id.as_str())
        {
            return Err(UnixRuntimeControlServerError::InvalidRequest);
        }
    }
    let environment = parse_environment_overrides(field_as_str(&fields[11])?)?;

    for entrypoint in fields[BASE_SPEC_FIELD_COUNT..].chunks_exact(ENTRYPOINT_FIELD_COUNT) {
        let id = RuntimeEntrypointId::parse(field_as_str(&entrypoint[0])?)
            .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
        let target_kind = field_as_str(&entrypoint[1])?;
        let target = field_as_str(&entrypoint[2])?;
        let protocol = field_as_str(&entrypoint[3])?;
        let port = field_as_str(&entrypoint[4])?;
        let path = field_as_str(&entrypoint[5])?;
        let health = field_as_str(&entrypoint[6])?;
        let service = field_as_str(&entrypoint[7])?;
        let http = if target_kind == "native-artifact" || protocol == NO_FIELD {
            if port != NO_FIELD || path != NO_FIELD || health != NO_FIELD {
                return Err(UnixRuntimeControlServerError::InvalidRequest);
            }
            None
        } else {
            if port == NO_FIELD || path == NO_FIELD {
                return Err(UnixRuntimeControlServerError::InvalidRequest);
            }
            let protocol = ContainerEndpointProtocol::parse(protocol)
                .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
            let port = port
                .parse::<u16>()
                .ok()
                .filter(|port| *port != 0)
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
            let health = (health != NO_FIELD).then_some(health);
            Some(
                ContainerHttpEndpoint::new(protocol, port, path, health)
                    .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?,
            )
        };
        if http.is_some() && target_kind != "endpoint" {
            return Err(UnixRuntimeControlServerError::InvalidRequest);
        }
        let service = if service == NO_FIELD {
            None
        } else {
            Some(
                RuntimeEntrypointId::parse(service)
                    .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?,
            )
        };
        if target_kind != "endpoint" && service.is_some() {
            return Err(UnixRuntimeControlServerError::InvalidRequest);
        }
        let entrypoint = match target_kind {
            "web-asset" => RuntimeEntrypoint::web_asset(
                id,
                PackagePath::parse(target)
                    .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?,
            ),
            "container-artifact" => RuntimeEntrypoint::container_artifact(
                id,
                PackagePath::parse(target)
                    .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?,
            ),
            "endpoint" => {
                let endpoint = RuntimeEndpointId::parse(target)
                    .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
                match (http, service) {
                    (Some(http), Some(service)) => {
                        RuntimeEntrypoint::container_endpoint_for_service(
                            id, service, endpoint, http,
                        )
                    }
                    (Some(http), None) => RuntimeEntrypoint::container_endpoint(id, endpoint, http),
                    (None, Some(service)) => {
                        RuntimeEntrypoint::service_endpoint(id, service, endpoint)
                    }
                    (None, None) => RuntimeEntrypoint::endpoint(id, endpoint),
                }
            }
            "native-artifact" => RuntimeEntrypoint::native_artifact(
                id,
                NativeArtifact::new(
                    PackagePath::parse(target)
                        .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?,
                    protocol,
                )
                .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?,
            ),
            _ => return Err(UnixRuntimeControlServerError::InvalidRequest),
        };
        runtime
            .add_entrypoint(entrypoint)
            .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
    }

    runtime
        .validate_services()
        .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;

    let mut spec = RuntimeInstallationSpec::new(
        AppIdentity::new(app_id, installation_id, publisher_id),
        version,
        runtime,
    );
    if let Some(data_dir) = data_dir {
        spec = spec.with_data_dir(data_dir);
    }
    spec = spec
        .with_network_egress(network_egress)
        .with_always_on(always_on)
        .with_memory_limit(memory_limit_bytes)
        .with_shared_services(shared_services)
        .with_environment_overrides(environment);
    Ok(spec)
}

fn parse_environment_overrides(
    value: &str,
) -> Result<Vec<(String, String)>, UnixRuntimeControlServerError> {
    let document: serde_json::Value =
        serde_json::from_str(value).map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
    let array = document
        .as_array()
        .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
    if array.len() > rumahl_core::MAX_ENVIRONMENT {
        return Err(UnixRuntimeControlServerError::InvalidRequest);
    }
    let mut entries: Vec<(String, String)> = Vec::with_capacity(array.len());
    for entry in array {
        let object = entry
            .as_object()
            .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
        if object.len() != 2 || object.keys().any(|key| key != "name" && key != "value") {
            return Err(UnixRuntimeControlServerError::InvalidRequest);
        }
        let name = object
            .get("name")
            .and_then(serde_json::Value::as_str)
            .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
        let value = object
            .get("value")
            .and_then(serde_json::Value::as_str)
            .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
        let name = ContainerEnvironmentName::parse(name)
            .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
        if value.len() > rumahl_core::MAX_ENVIRONMENT_VALUE_BYTES
            || value.contains('\0')
            || value.contains('\n')
            || value.contains('\r')
            || entries
                .iter()
                .any(|(existing, _)| existing == name.as_str())
        {
            return Err(UnixRuntimeControlServerError::InvalidRequest);
        }
        entries.push((name.as_str().to_owned(), value.to_owned()));
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(entries)
}

fn parse_shared_services(
    value: &str,
) -> Result<Vec<SharedServiceBinding>, UnixRuntimeControlServerError> {
    let document: serde_json::Value =
        serde_json::from_str(value).map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
    let array = document
        .as_array()
        .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
    if array.len() > rumahl_core::MAX_SERVICES {
        return Err(UnixRuntimeControlServerError::InvalidRequest);
    }
    let mut bindings = Vec::with_capacity(array.len());
    for entry in array {
        let object = entry
            .as_object()
            .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
        if object.len() != 3 {
            return Err(UnixRuntimeControlServerError::InvalidRequest);
        }
        let service_id = RuntimeEntrypointId::parse(
            object
                .get("service")
                .and_then(serde_json::Value::as_str)
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
        )
        .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
        let provider_installation_id = InstallationId::parse(
            object
                .get("providerInstallation")
                .and_then(serde_json::Value::as_str)
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
        )
        .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
        let provider_service_id = RuntimeEntrypointId::parse(
            object
                .get("providerService")
                .and_then(serde_json::Value::as_str)
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
        )
        .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
        bindings.push(SharedServiceBinding::new(
            service_id,
            provider_installation_id,
            provider_service_id,
        ));
    }
    Ok(bindings)
}

fn parse_services(value: &str) -> Result<Vec<ContainerService>, UnixRuntimeControlServerError> {
    let document: serde_json::Value =
        serde_json::from_str(value).map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
    let array = document
        .as_array()
        .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
    if array.len() > rumahl_core::MAX_SERVICES {
        return Err(UnixRuntimeControlServerError::InvalidRequest);
    }
    let mut services = Vec::with_capacity(array.len());
    for entry in array {
        let object = entry
            .as_object()
            .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
        let id = RuntimeEntrypointId::parse(
            object
                .get("id")
                .and_then(serde_json::Value::as_str)
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
        )
        .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
        let image = ContainerImageReference::parse(
            object
                .get("image")
                .and_then(serde_json::Value::as_str)
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
        )
        .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
        let mut service = ContainerService::new(id, image);

        let mut environment = Vec::new();
        for entry in array_field(object, "environment")? {
            let entry = entry
                .as_object()
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
            let name = entry
                .get("name")
                .and_then(serde_json::Value::as_str)
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
            let value = match (entry.get("value"), entry.get("secret")) {
                (Some(value), None) => ContainerEnvironmentValue::Plain(
                    value
                        .as_str()
                        .ok_or(UnixRuntimeControlServerError::InvalidRequest)?
                        .to_owned(),
                ),
                (None, Some(secret)) => ContainerEnvironmentValue::Secret(
                    RuntimeEntrypointId::parse(
                        secret
                            .as_str()
                            .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
                    )
                    .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?,
                ),
                _ => return Err(UnixRuntimeControlServerError::InvalidRequest),
            };
            environment.push(
                ContainerEnvironment::new(name, value)
                    .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?,
            );
        }
        service = service.with_environment(environment);

        let mut volumes = Vec::new();
        for volume in array_field(object, "volumes")? {
            let volume = volume
                .as_object()
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
            let name = RuntimeEntrypointId::parse(
                volume
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
            )
            .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
            let path = ContainerPath::parse(
                volume
                    .get("path")
                    .and_then(serde_json::Value::as_str)
                    .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
            )
            .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
            let read_only = volume
                .get("readOnly")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            volumes.push(ContainerVolume::new(name, path, read_only));
        }
        service = service.with_volumes(volumes);

        let mut dependencies = Vec::new();
        for dependency in array_field(object, "dependsOn")? {
            dependencies.push(
                RuntimeEntrypointId::parse(
                    dependency
                        .as_str()
                        .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
                )
                .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?,
            );
        }
        service = service.with_dependencies(dependencies);

        let mut ports = Vec::new();
        for port in array_field(object, "ports")? {
            let port = port
                .as_object()
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
            let container = port
                .get("container")
                .and_then(serde_json::Value::as_u64)
                .and_then(|value| u16::try_from(value).ok())
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
            let host = port
                .get("host")
                .and_then(serde_json::Value::as_u64)
                .and_then(|value| u16::try_from(value).ok())
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
            let protocol = ContainerPortProtocol::parse(
                port.get("protocol")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("tcp"),
            )
            .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
            ports.push(
                ContainerPort::new(container, host, protocol)
                    .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?,
            );
        }
        service = service.with_ports(ports);

        let mut capabilities = Vec::new();
        for capability in array_field(object, "capabilities")? {
            capabilities.push(
                ContainerCapability::parse(
                    capability
                        .as_str()
                        .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
                )
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
            );
        }
        service = service.with_capabilities(capabilities);

        let mut devices = Vec::new();
        for device in array_field(object, "devices")? {
            devices.push(
                ContainerDevice::parse(
                    device
                        .as_str()
                        .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
                )
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
            );
        }
        service = service.with_devices(devices);

        let mut sysctls = Vec::new();
        for sysctl in array_field(object, "sysctls")? {
            let sysctl = sysctl
                .as_object()
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
            let name = sysctl
                .get("name")
                .and_then(serde_json::Value::as_str)
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
            let value = sysctl
                .get("value")
                .and_then(serde_json::Value::as_str)
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
            sysctls.push(
                ContainerSysctl::parse(name, value)
                    .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
            );
        }
        service = service.with_sysctls(sysctls);

        if let Some(network) = object.get("network").and_then(serde_json::Value::as_str) {
            service = service.with_network(
                ContainerNetwork::parse(network)
                    .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
            );
        }
        if let Some(user) = object.get("user").and_then(serde_json::Value::as_str) {
            service = service.with_user(
                ContainerUser::parse(user).ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
            );
        }
        if let Some(read_only) = object
            .get("readOnlyRootfs")
            .and_then(serde_json::Value::as_bool)
        {
            service = service.with_read_only_rootfs(read_only);
        }
        let mut command = Vec::new();
        for argument in array_field(object, "command")? {
            command.push(
                argument
                    .as_str()
                    .ok_or(UnixRuntimeControlServerError::InvalidRequest)?
                    .to_owned(),
            );
        }
        service = service.with_command(command);
        let service_kind = match object.get("serviceKind") {
            None | Some(serde_json::Value::Null) => None,
            Some(value) => Some(
                RuntimeEntrypointId::parse(
                    value
                        .as_str()
                        .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
                )
                .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?,
            ),
        };
        let sharing = match object.get("sharing").and_then(serde_json::Value::as_str) {
            None => rumahl_core::ServiceSharing::Optional,
            Some(value) => rumahl_core::ServiceSharing::parse(value)
                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
        };
        let min_version = match object.get("minVersion") {
            None | Some(serde_json::Value::Null) => None,
            Some(value) => Some(
                AppVersion::parse(
                    value
                        .as_str()
                        .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
                )
                .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?,
            ),
        };
        let fixed_version = match object.get("fixedVersion") {
            None | Some(serde_json::Value::Null) => None,
            Some(value) => Some(
                AppVersion::parse(
                    value
                        .as_str()
                        .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
                )
                .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?,
            ),
        };
        let sharing_env = match object.get("sharingEnv") {
            None | Some(serde_json::Value::Null) => None,
            Some(value) => {
                let env = value
                    .as_object()
                    .ok_or(UnixRuntimeControlServerError::InvalidRequest)?;
                let name = |key: &str| -> Result<_, UnixRuntimeControlServerError> {
                    match env.get(key) {
                        None | Some(serde_json::Value::Null) => Ok(None),
                        Some(value) => ContainerEnvironmentName::parse(
                            value
                                .as_str()
                                .ok_or(UnixRuntimeControlServerError::InvalidRequest)?,
                        )
                        .map(Some)
                        .map_err(|_| UnixRuntimeControlServerError::InvalidRequest),
                    }
                };
                Some(rumahl_core::ServiceSharingEnv::new(
                    name("host")?,
                    name("port")?,
                    name("database")?,
                    name("user")?,
                    name("password")?,
                ))
            }
        };
        service = service
            .with_service_kind(service_kind)
            .with_sharing(sharing)
            .with_sharing_env(sharing_env)
            .with_min_version(min_version)
            .with_fixed_version(fixed_version);
        service
            .validate()
            .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)?;
        services.push(service);
    }
    Ok(services)
}

fn array_field<'a>(
    object: &'a serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> Result<&'a [serde_json::Value], UnixRuntimeControlServerError> {
    match object.get(name) {
        None => Ok(&[]),
        Some(value) => value
            .as_array()
            .map(Vec::as_slice)
            .ok_or(UnixRuntimeControlServerError::InvalidRequest),
    }
}

fn parse_installation_id(
    fields: &[Vec<u8>],
) -> Result<InstallationId, UnixRuntimeControlServerError> {
    InstallationId::parse(field_as_str(&fields[0])?)
        .map_err(|_| UnixRuntimeControlServerError::InvalidRequest)
}

fn field_as_str(field: &[u8]) -> Result<&str, UnixRuntimeControlServerError> {
    std::str::from_utf8(field).map_err(|_| UnixRuntimeControlServerError::InvalidRequest)
}

fn runtime_kind_name(kind: RuntimeKind) -> &'static str {
    match kind {
        RuntimeKind::Web => "web",
        RuntimeKind::Container => "container",
        RuntimeKind::Native => "native",
        RuntimeKind::Upstream => "upstream",
    }
}

fn parse_runtime_kind(value: &str) -> Result<RuntimeKind, UnixRuntimeControlServerError> {
    match value {
        "web" => Ok(RuntimeKind::Web),
        "container" => Ok(RuntimeKind::Container),
        "native" => Ok(RuntimeKind::Native),
        "upstream" => Ok(RuntimeKind::Upstream),
        _ => Err(UnixRuntimeControlServerError::InvalidRequest),
    }
}

fn encode_state(state: AppRuntimeInstallationState) -> u8 {
    match state {
        AppRuntimeInstallationState::Absent => STATE_ABSENT,
        AppRuntimeInstallationState::Prepared => STATE_PREPARED,
        AppRuntimeInstallationState::Active => STATE_ACTIVE,
    }
}

fn decode_state(value: u8) -> Option<AppRuntimeInstallationState> {
    match value {
        STATE_ABSENT => Some(AppRuntimeInstallationState::Absent),
        STATE_PREPARED => Some(AppRuntimeInstallationState::Prepared),
        STATE_ACTIVE => Some(AppRuntimeInstallationState::Active),
        _ => None,
    }
}

fn target_outcome_is_valid(operation: u8, outcome: &RuntimeControlTargetOutcome) -> bool {
    let RuntimeControlTargetOutcome::Accepted { state, changed } = outcome else {
        return true;
    };

    match operation {
        OP_PREPARE | OP_PREPARE_PROGRESS => matches!(
            state,
            AppRuntimeInstallationState::Prepared | AppRuntimeInstallationState::Active
        ),
        OP_ACTIVATE | OP_ACTIVATE_PROGRESS => *state == AppRuntimeInstallationState::Active,
        OP_STATE => !changed,
        OP_DEACTIVATE => *state != AppRuntimeInstallationState::Active,
        OP_REMOVE => *state == AppRuntimeInstallationState::Absent,
        _ => false,
    }
}

fn rejection_error(stream: &mut UnixStream) -> UnixAppRuntimeProviderError {
    // Rejections may carry a bounded JSON reason after the fixed header until
    // the server closes the connection. Older servers send only the header.
    let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
    let mut payload = Vec::new();
    let mut chunk = [0_u8; 256];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                if payload.len() + read > 1024 {
                    break;
                }
                payload.extend_from_slice(&chunk[..read]);
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                break;
            }
            Err(_) => break,
        }
    }
    if payload.is_empty() {
        return UnixAppRuntimeProviderError::Rejected;
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&payload) else {
        return UnixAppRuntimeProviderError::Rejected;
    };
    let code = value
        .get("code")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("runtime-operation-failed")
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
        .take(64)
        .collect::<String>();
    let detail = value
        .get("detail")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .chars()
        .filter(|character| !character.is_control())
        .take(300)
        .collect::<String>();
    UnixAppRuntimeProviderError::RejectedWithReason {
        code: if code.is_empty() {
            "runtime-operation-failed".to_owned()
        } else {
            code
        },
        detail,
    }
}

fn progress_reporter(
    stream: &UnixStream,
) -> Result<RuntimeProgressReporter, UnixRuntimeControlServerError> {
    let writer = stream
        .try_clone()
        .map_err(UnixRuntimeControlServerError::ConfigureConnection)?;
    let writer = Mutex::new(writer);
    Ok(Arc::new(move |percent: u8, detail: &str| {
        let Ok(mut stream) = writer.lock() else {
            return;
        };
        let _ = write_progress_frame(&mut stream, percent, detail);
    }))
}

fn write_progress_frame(stream: &mut UnixStream, percent: u8, detail: &str) -> io::Result<()> {
    let cleaned: String = detail
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    let detail = cleaned.trim();
    let mut bytes = detail.as_bytes();
    if bytes.len() > MAX_PROGRESS_DETAIL_LENGTH {
        let mut boundary = MAX_PROGRESS_DETAIL_LENGTH;
        while boundary > 0 && !detail.is_char_boundary(boundary) {
            boundary -= 1;
        }
        bytes = &bytes[..boundary];
    }
    let length = u16::try_from(bytes.len()).unwrap_or(0);
    let mut frame = Vec::with_capacity(8 + bytes.len());
    frame.extend_from_slice(PROTOCOL_MAGIC);
    frame.push(STATUS_PROGRESS);
    frame.push(percent.min(100));
    frame.extend_from_slice(&length.to_be_bytes());
    frame.extend_from_slice(&bytes[..usize::from(length)]);
    stream.write_all(&frame)
}

fn write_response(stream: &mut UnixStream, outcome: RuntimeControlTargetOutcome) -> io::Result<()> {
    let (status, state, changed) = match outcome {
        RuntimeControlTargetOutcome::Accepted { state, changed } => {
            (STATUS_OK, encode_state(state), u8::from(changed))
        }
        RuntimeControlTargetOutcome::Conflict => (STATUS_CONFLICT, STATE_ABSENT, 0),
        RuntimeControlTargetOutcome::Rejected => (STATUS_REJECTED, STATE_ABSENT, 0),
    };
    stream.write_all(&[
        PROTOCOL_MAGIC[0],
        PROTOCOL_MAGIC[1],
        PROTOCOL_MAGIC[2],
        PROTOCOL_MAGIC[3],
        status,
        state,
        changed,
    ])
}

fn write_error_response(
    stream: &mut UnixStream,
    details: &RuntimeControlErrorDetails,
) -> io::Result<()> {
    let payload = serde_json::json!({
        "code": details.code,
        "detail": details.detail,
    })
    .to_string();
    stream.write_all(&[
        PROTOCOL_MAGIC[0],
        PROTOCOL_MAGIC[1],
        PROTOCOL_MAGIC[2],
        PROTOCOL_MAGIC[3],
        STATUS_REJECTED,
        STATE_ABSENT,
        0,
    ])?;
    stream.write_all(payload.as_bytes())
}

fn write_endpoint_response(
    stream: &mut UnixStream,
    address: Option<&RuntimeEndpointAddress>,
) -> io::Result<()> {
    let text = address
        .map(ToString::to_string)
        .unwrap_or_else(|| NO_FIELD.to_owned());
    let length = u8::try_from(text.len()).map_err(|_| io::Error::other("endpoint too long"))?;
    stream.write_all(&[
        PROTOCOL_MAGIC[0],
        PROTOCOL_MAGIC[1],
        PROTOCOL_MAGIC[2],
        PROTOCOL_MAGIC[3],
        STATUS_OK,
        STATE_ACTIVE,
        0,
        length,
    ])?;
    stream.write_all(text.as_bytes())
}

fn encode_log_page(page: &RuntimeLogPage) -> io::Result<Vec<u8>> {
    let lines: Vec<serde_json::Value> = page
        .lines
        .iter()
        .map(|line| {
            serde_json::json!({
                "timestamp": line.timestamp,
                "stream": line.stream,
                "service": line.service,
                "message": line.message,
            })
        })
        .collect();
    serde_json::to_vec(&serde_json::json!({
        "lines": lines,
        "truncated": page.truncated,
    }))
    .map_err(|_| io::Error::other("logs response encoding failed"))
}

fn decode_log_page(payload: &[u8]) -> Result<RuntimeLogPage, UnixAppRuntimeProviderError> {
    let value: serde_json::Value = serde_json::from_slice(payload)
        .map_err(|_| UnixAppRuntimeProviderError::InvalidResponse)?;
    let object = value
        .as_object()
        .ok_or(UnixAppRuntimeProviderError::InvalidResponse)?;
    let array = object
        .get("lines")
        .and_then(serde_json::Value::as_array)
        .ok_or(UnixAppRuntimeProviderError::InvalidResponse)?;
    if array.len() > MAX_LOG_LINES {
        return Err(UnixAppRuntimeProviderError::InvalidResponse);
    }
    let truncated = object
        .get("truncated")
        .and_then(serde_json::Value::as_bool)
        .ok_or(UnixAppRuntimeProviderError::InvalidResponse)?;
    let mut lines = Vec::with_capacity(array.len());
    for entry in array {
        let record = entry
            .as_object()
            .ok_or(UnixAppRuntimeProviderError::InvalidResponse)?;
        let timestamp = record
            .get("timestamp")
            .and_then(serde_json::Value::as_str)
            .filter(|value| value.len() <= MAX_LOG_BOUND_LENGTH)
            .ok_or(UnixAppRuntimeProviderError::InvalidResponse)?;
        let stream = record
            .get("stream")
            .and_then(serde_json::Value::as_str)
            .filter(|value| matches!(*value, "stdout" | "stderr"))
            .ok_or(UnixAppRuntimeProviderError::InvalidResponse)?;
        let service = record
            .get("service")
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.is_empty() && value.len() <= 128)
            .ok_or(UnixAppRuntimeProviderError::InvalidResponse)?;
        let message = record
            .get("message")
            .and_then(serde_json::Value::as_str)
            .filter(|value| value.len() <= MAX_LOG_MESSAGE_BYTES + 32)
            .ok_or(UnixAppRuntimeProviderError::InvalidResponse)?;
        lines.push(RuntimeLogLine {
            timestamp: timestamp.to_owned(),
            stream: stream.to_owned(),
            service: service.to_owned(),
            message: message.to_owned(),
        });
    }
    Ok(RuntimeLogPage { lines, truncated })
}

fn write_logs_response(stream: &mut UnixStream, page: Option<&RuntimeLogPage>) -> io::Result<()> {
    let (status, payload) = match page {
        Some(page) => (STATUS_OK, encode_log_page(page)?),
        None => (STATUS_REJECTED, Vec::new()),
    };
    if payload.len() > MAX_LOG_RESPONSE_BYTES {
        return Err(io::Error::other("logs response too large"));
    }
    let length =
        u32::try_from(payload.len()).map_err(|_| io::Error::other("logs response too large"))?;
    let header = [
        PROTOCOL_MAGIC[0],
        PROTOCOL_MAGIC[1],
        PROTOCOL_MAGIC[2],
        PROTOCOL_MAGIC[3],
        status,
        0,
        0,
        0,
        length.to_be_bytes()[0],
        length.to_be_bytes()[1],
        length.to_be_bytes()[2],
        length.to_be_bytes()[3],
    ];
    stream.write_all(&header)?;
    stream.write_all(&payload)
}

impl fmt::Display for UnixAppRuntimeProviderConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SocketPathMustBeAbsolute => {
                write!(f, "runtime provider socket path must be absolute")
            }
            Self::ZeroTimeout => write!(f, "runtime provider timeout must be non-zero"),
            Self::DataRootMustBeAbsolute => {
                write!(f, "app data root must be absolute")
            }
        }
    }
}

impl Error for UnixAppRuntimeProviderConfigError {}

impl fmt::Display for UnixAppRuntimeProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connect(_) => write!(f, "runtime provider socket connection failed"),
            Self::ConfigureConnection(_) => {
                write!(f, "runtime provider socket setup failed")
            }
            Self::PeerCredentials(_) => {
                write!(f, "runtime provider peer authentication failed")
            }
            Self::UnexpectedPeerUid { expected, actual } => write!(
                f,
                "runtime supervisor UID {actual} does not match expected UID {expected}"
            ),
            Self::InvalidRequest => write!(f, "runtime provider request is invalid"),
            Self::Write(_) => write!(f, "runtime provider request failed"),
            Self::Read(_) => write!(f, "runtime provider response failed"),
            Self::InvalidResponse => write!(f, "runtime provider response is invalid"),
            Self::ConflictingReplay => {
                write!(
                    f,
                    "runtime operation conflicts with an earlier installation"
                )
            }
            Self::Rejected => write!(f, "runtime operation was rejected"),
            Self::RejectedWithReason { code, detail } if detail.is_empty() => {
                write!(f, "runtime operation failed ({code})")
            }
            Self::RejectedWithReason { code, detail } => {
                write!(f, "runtime operation failed ({code}): {detail}")
            }
        }
    }
}

impl Error for UnixAppRuntimeProviderError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Connect(error)
            | Self::ConfigureConnection(error)
            | Self::PeerCredentials(error)
            | Self::Write(error)
            | Self::Read(error) => Some(error),
            _ => None,
        }
    }
}

impl fmt::Display for UnixRuntimeControlServerConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SocketPathMustBeAbsolute => {
                write!(f, "runtime control server socket path must be absolute")
            }
            Self::ZeroTimeout => write!(f, "runtime control server timeout must be non-zero"),
            Self::InvalidSocketMode => {
                write!(f, "runtime control server socket mode must be 0600 or 0660")
            }
        }
    }
}

impl Error for UnixRuntimeControlServerConfigError {}

impl fmt::Display for UnixRuntimeControlServerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bind(_) => write!(f, "runtime control server socket bind failed"),
            Self::SetSocketPermissions(_) => {
                write!(f, "runtime control server socket permission setup failed")
            }
            Self::Accept(_) => write!(f, "runtime control server accept failed"),
            Self::ConfigureConnection(_) => {
                write!(f, "runtime control server connection setup failed")
            }
            Self::PeerCredentials(_) => {
                write!(f, "runtime control server peer authentication failed")
            }
            Self::UnexpectedPeerUid { expected, actual } => write!(
                f,
                "runtime provider UID {actual} does not match expected UID {expected}"
            ),
            Self::Read(_) => write!(f, "runtime control request read failed"),
            Self::InvalidRequest => write!(f, "runtime control request is invalid"),
            Self::Target => write!(f, "runtime control target failed"),
            Self::InvalidTargetOutcome => {
                write!(f, "runtime control target returned invalid state")
            }
            Self::Write(_) => write!(f, "runtime control response write failed"),
        }
    }
}

impl Error for UnixRuntimeControlServerError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Bind(error)
            | Self::SetSocketPermissions(error)
            | Self::Accept(error)
            | Self::ConfigureConnection(error)
            | Self::PeerCredentials(error)
            | Self::Read(error)
            | Self::Write(error) => Some(error),
            Self::UnexpectedPeerUid { .. }
            | Self::InvalidRequest
            | Self::Target
            | Self::InvalidTargetOutcome => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;
    use std::sync::{Arc, Mutex};
    use std::thread;

    use super::*;
    use crate::test_support::unique_test_root;
    use rumahl_core::{AppManifest, AppManifestValidator};

    #[derive(Default)]
    struct MemoryTarget {
        runtime: Mutex<Option<(RuntimeInstallationSpec, AppRuntimeInstallationState)>>,
    }

    impl RuntimeControlTarget for Arc<MemoryTarget> {
        type Error = Infallible;

        fn prepare(
            &self,
            spec: RuntimeInstallationSpec,
        ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
            let mut runtime = self.runtime.lock().unwrap();
            match runtime.as_ref() {
                Some((existing, state)) if existing == &spec => {
                    Ok(RuntimeControlTargetOutcome::Accepted {
                        state: *state,
                        changed: false,
                    })
                }
                Some(_) => Ok(RuntimeControlTargetOutcome::Conflict),
                None => {
                    *runtime = Some((spec, AppRuntimeInstallationState::Prepared));
                    Ok(RuntimeControlTargetOutcome::Accepted {
                        state: AppRuntimeInstallationState::Prepared,
                        changed: true,
                    })
                }
            }
        }

        fn prepare_with_progress(
            &self,
            spec: RuntimeInstallationSpec,
            progress: &RuntimeProgressReporter,
        ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
            progress(37, "Downloading app image (4/9 layers)");
            progress(82, "Creating app container");
            self.prepare(spec)
        }

        fn activate(
            &self,
            spec: RuntimeInstallationSpec,
        ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
            let mut runtime = self.runtime.lock().unwrap();
            let Some((existing, state)) = runtime.as_mut() else {
                return Ok(RuntimeControlTargetOutcome::Rejected);
            };
            if existing != &spec {
                return Ok(RuntimeControlTargetOutcome::Conflict);
            }
            let changed = *state != AppRuntimeInstallationState::Active;
            *state = AppRuntimeInstallationState::Active;
            Ok(RuntimeControlTargetOutcome::Accepted {
                state: *state,
                changed,
            })
        }

        fn activate_with_progress(
            &self,
            spec: RuntimeInstallationSpec,
            progress: &RuntimeProgressReporter,
        ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
            progress(
                64,
                "Waiting for the app to respond (2 s): connection refused",
            );
            self.activate(spec)
        }

        fn installation_state(
            &self,
            installation_id: InstallationId,
        ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
            let runtime = self.runtime.lock().unwrap();
            let state = runtime
                .as_ref()
                .filter(|(spec, _)| spec.identity().installation_id() == &installation_id)
                .map(|(_, state)| *state)
                .unwrap_or(AppRuntimeInstallationState::Absent);
            Ok(RuntimeControlTargetOutcome::Accepted {
                state,
                changed: false,
            })
        }

        fn usage(
            &self,
            installation_id: InstallationId,
        ) -> Result<Option<rumahl_core::RuntimeUsage>, Self::Error> {
            let runtime = self.runtime.lock().unwrap();
            Ok(runtime
                .as_ref()
                .filter(|(spec, state)| {
                    spec.identity().installation_id() == &installation_id
                        && *state == AppRuntimeInstallationState::Active
                })
                .map(|_| rumahl_core::RuntimeUsage {
                    cpu_percent: 12.5,
                    memory_bytes: 4096,
                }))
        }

        fn deactivate(
            &self,
            installation_id: InstallationId,
        ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
            let mut runtime = self.runtime.lock().unwrap();
            let Some((spec, state)) = runtime.as_mut() else {
                return Ok(RuntimeControlTargetOutcome::Accepted {
                    state: AppRuntimeInstallationState::Absent,
                    changed: false,
                });
            };
            if spec.identity().installation_id() != &installation_id {
                return Ok(RuntimeControlTargetOutcome::Accepted {
                    state: AppRuntimeInstallationState::Absent,
                    changed: false,
                });
            }
            let changed = *state == AppRuntimeInstallationState::Active;
            *state = AppRuntimeInstallationState::Prepared;
            Ok(RuntimeControlTargetOutcome::Accepted {
                state: *state,
                changed,
            })
        }

        fn remove(
            &self,
            installation_id: InstallationId,
        ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
            let mut runtime = self.runtime.lock().unwrap();
            let Some((spec, state)) = runtime.as_ref() else {
                return Ok(RuntimeControlTargetOutcome::Accepted {
                    state: AppRuntimeInstallationState::Absent,
                    changed: false,
                });
            };
            if spec.identity().installation_id() != &installation_id {
                return Ok(RuntimeControlTargetOutcome::Accepted {
                    state: AppRuntimeInstallationState::Absent,
                    changed: false,
                });
            }
            if *state == AppRuntimeInstallationState::Active {
                return Ok(RuntimeControlTargetOutcome::Rejected);
            }
            *runtime = None;
            Ok(RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Absent,
                changed: true,
            })
        }

        fn endpoint(
            &self,
            installation_id: InstallationId,
        ) -> Result<Option<RuntimeEndpointAddress>, Self::Error> {
            let runtime = self.runtime.lock().unwrap();
            Ok(runtime.as_ref().and_then(|(spec, state)| {
                (*state == AppRuntimeInstallationState::Active
                    && *spec.identity().installation_id() == installation_id)
                    .then(|| {
                        RuntimeEndpointAddress::new(Ipv4Addr::new(172, 30, 0, 2), 8080).unwrap()
                    })
            }))
        }
    }

    fn test_root() -> PathBuf {
        unique_test_root('p')
    }

    fn current_uid() -> u32 {
        // SAFETY: `geteuid` has no preconditions.
        unsafe { libc::geteuid() }
    }

    fn installed_app(version: AppVersion) -> InstalledApp {
        let mut runtime = RuntimeDescriptor::container();
        runtime
            .add_entrypoint(RuntimeEntrypoint::container_artifact(
                RuntimeEntrypointId::parse("service").unwrap(),
                PackagePath::parse("runtime/server.oci").unwrap(),
            ))
            .unwrap();
        runtime
            .add_entrypoint(RuntimeEntrypoint::container_endpoint(
                RuntimeEntrypointId::parse("main").unwrap(),
                RuntimeEndpointId::parse("web").unwrap(),
                ContainerHttpEndpoint::http(8080, "/", Some("/healthz")).unwrap(),
            ))
            .unwrap();
        let manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            version,
            "Notes",
            runtime,
        )
        .unwrap();
        InstalledApp::create(manifest, &AppManifestValidator::new()).unwrap()
    }

    #[test]
    fn endpoint_http_metadata_survives_the_supervisor_protocol() {
        let app = installed_app(AppVersion::new(1, 0, 0));
        let fields = encode_spec(&app, None, false, false, 0).unwrap();
        let spec = parse_spec(&fields).unwrap();
        let (id, http) = spec.runtime().container_http_endpoint().unwrap();
        assert_eq!(id.as_str(), "main");
        assert_eq!(http.port(), 8080);
        assert_eq!(http.path(), "/");
        assert_eq!(http.health_path(), Some("/healthz"));
        let limited = encode_spec(&app, None, false, false, 512 * 1024 * 1024).unwrap();
        let limited_spec = parse_spec(&limited).unwrap();
        assert_eq!(limited_spec.memory_limit_bytes(), 512 * 1024 * 1024);
        // A malformed or out-of-range memory limit is rejected.
        let mut invalid = limited;
        invalid[8] = b"1".to_vec();
        assert!(parse_spec(&invalid).is_err());
    }

    #[test]
    fn shared_service_metadata_survives_the_supervisor_protocol() {
        let image = ContainerImageReference::parse(format!(
            "docker.io/valkey/valkey@sha256:{}",
            "b".repeat(64)
        ))
        .unwrap();
        let service = ContainerService::new(RuntimeEntrypointId::parse("cache").unwrap(), image)
            .with_service_kind(Some(RuntimeEntrypointId::parse("valkey").unwrap()))
            .with_sharing(rumahl_core::ServiceSharing::Optional)
            .with_min_version(Some(AppVersion::new(7, 0, 0)));
        let mut runtime = RuntimeDescriptor::container();
        runtime.add_service(service).unwrap();
        let manifest = AppManifest::new(
            AppId::parse("com.rumahl.photos").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Photos",
            runtime,
        )
        .unwrap();
        let app = InstalledApp::create(manifest, &AppManifestValidator::new()).unwrap();
        let provider_installation = InstallationId::new();
        let binding = SharedServiceBinding::new(
            RuntimeEntrypointId::parse("cache").unwrap(),
            provider_installation,
            RuntimeEntrypointId::parse("cache").unwrap(),
        );
        let fields = encode_spec_with_shared(
            &app,
            None,
            false,
            true,
            0,
            std::slice::from_ref(&binding),
            &[],
            &[],
        )
        .unwrap();
        let spec = parse_spec(&fields).unwrap();
        assert_eq!(spec.shared_services(), &[binding]);
        let service = &spec.runtime().services()[0];
        assert_eq!(
            service.service_kind().map(|kind| kind.as_str()),
            Some("valkey")
        );
        assert_eq!(service.min_version(), Some(&AppVersion::new(7, 0, 0)));
        assert_eq!(service.sharing(), rumahl_core::ServiceSharing::Optional);
    }

    #[test]
    fn environment_overrides_survive_the_supervisor_protocol() {
        let app = installed_app(AppVersion::new(1, 0, 0));
        let fields = encode_spec_with_shared(
            &app,
            None,
            false,
            false,
            0,
            &[],
            &[
                ("TS_ROUTES".to_owned(), "192.168.0.0/16".to_owned()),
                ("TS_AUTHKEY".to_owned(), "tskey-auth-example".to_owned()),
            ],
            &[],
        )
        .unwrap();
        let spec = parse_spec(&fields).unwrap();
        assert_eq!(
            spec.environment(),
            &[
                ("TS_AUTHKEY".to_owned(), "tskey-auth-example".to_owned()),
                ("TS_ROUTES".to_owned(), "192.168.0.0/16".to_owned())
            ]
        );
        let mut duplicate = fields.clone();
        duplicate[11] = br#"[{"name":"A","value":"1"},{"name":"A","value":"2"}]"#.to_vec();
        assert!(parse_spec(&duplicate).is_err());
        let mut linebreak = fields;
        linebreak[11] = br#"[{"name":"A","value":"one\ntwo"}]"#.to_vec();
        assert!(parse_spec(&linebreak).is_err());
    }

    #[test]
    fn service_port_overrides_replace_only_the_host_port() {
        let image = ContainerImageReference::parse(format!(
            "ghcr.io/rumahl/stack@sha256:{}",
            "a".repeat(64)
        ))
        .unwrap();
        let service = ContainerService::new(RuntimeEntrypointId::parse("main").unwrap(), image)
            .with_ports(vec![
                ContainerPort::new(53, 53, ContainerPortProtocol::Udp).unwrap(),
                ContainerPort::new(53, 53, ContainerPortProtocol::Tcp).unwrap(),
                ContainerPort::new(3000, 3000, ContainerPortProtocol::Tcp).unwrap(),
            ]);
        let mut runtime = RuntimeDescriptor::container();
        runtime.add_service(service).unwrap();
        runtime
            .add_entrypoint(RuntimeEntrypoint::container_endpoint_for_service(
                RuntimeEntrypointId::parse("web").unwrap(),
                RuntimeEntrypointId::parse("main").unwrap(),
                RuntimeEndpointId::parse("http").unwrap(),
                ContainerHttpEndpoint::http(3000, "/", None).unwrap(),
            ))
            .unwrap();
        let manifest = AppManifest::new(
            AppId::parse("com.rumahl.dns").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "DNS",
            runtime,
        )
        .unwrap();
        let app = InstalledApp::create(manifest, &AppManifestValidator::new()).unwrap();
        let fields = encode_spec_with_shared(
            &app,
            None,
            false,
            false,
            0,
            &[],
            &[],
            &[
                ("main:53".to_owned(), 23_001),
                ("main:3000".to_owned(), 23_002),
            ],
        )
        .unwrap();
        let spec = parse_spec(&fields).unwrap();
        let ports = spec.runtime().services()[0].ports();
        assert_eq!(ports.len(), 3);
        assert!(
            ports
                .iter()
                .filter(|port| port.container() == 53)
                .all(|port| port.host() == 23_001)
        );
        assert_eq!(
            ports
                .iter()
                .find(|port| port.container() == 3000)
                .unwrap()
                .host(),
            23_002
        );
        assert_eq!(
            ports
                .iter()
                .find(|port| port.protocol() == ContainerPortProtocol::Udp)
                .unwrap()
                .container(),
            53
        );
    }

    #[test]
    fn native_spec_survives_the_supervisor_protocol() {
        let mut runtime = RuntimeDescriptor::native();
        runtime
            .add_entrypoint(RuntimeEntrypoint::native_artifact(
                RuntimeEntrypointId::parse("main").unwrap(),
                NativeArtifact::new(
                    PackagePath::parse("runtime/helper").unwrap(),
                    "x86_64-unknown-linux-gnu",
                )
                .unwrap(),
            ))
            .unwrap();
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.native").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Native",
            runtime,
        )
        .unwrap();
        manifest
            .declare_system_kind(rumahl_core::SystemAppKind::App)
            .unwrap();
        let app = InstalledApp::create(manifest, &AppManifestValidator::new()).unwrap();
        let fields = encode_spec(&app, None, false, false, 0).unwrap();
        let spec = parse_spec(&fields).unwrap();
        assert_eq!(spec.runtime().kind(), RuntimeKind::Native);
        assert_eq!(spec.runtime().entrypoints().len(), 1);
    }

    #[test]
    fn native_package_manifest_survives_the_supervisor_protocol() {
        let template = serde_json::json!({
            "formatVersion": 1,
            "publisherId": "com.rumahl",
            "app": {
                "appId": "com.rumahl.native",
                "version": "1.0.0",
                "displayName": "Native Helper",
                "system": "app",
                "runtime": {
                    "kind": "native",
                    "entrypoints": [
                        { "id": "main", "kind": "native-artifact", "path": "runtime/helper", "abi": "x86_64-unknown-linux-gnu" },
                    ],
                },
            },
        });
        let package = rumahl_app_packages::PackageManifest::from_bytes(
            &serde_json::to_vec(&template).unwrap(),
        )
        .unwrap();
        let manifest = package.to_app_manifest().unwrap();
        let app = InstalledApp::create(manifest, &AppManifestValidator::new()).unwrap();
        let fields = encode_spec(&app, None, false, false, 0).unwrap();
        let spec = parse_spec(&fields).unwrap();
        assert_eq!(spec.runtime().kind(), RuntimeKind::Native);
    }

    #[test]
    fn service_stack_survives_the_supervisor_protocol() {
        let image = ContainerImageReference::parse(format!(
            "ghcr.io/rumahl/stack@sha256:{}",
            "a".repeat(64)
        ))
        .unwrap();
        let service = ContainerService::new(RuntimeEntrypointId::parse("app").unwrap(), image)
            .with_environment(vec![
                ContainerEnvironment::new(
                    "DB_PASSWORD",
                    ContainerEnvironmentValue::Secret(
                        RuntimeEntrypointId::parse("db-password").unwrap(),
                    ),
                )
                .unwrap(),
            ])
            .with_volumes(vec![ContainerVolume::new(
                RuntimeEntrypointId::parse("data").unwrap(),
                ContainerPath::parse("/data").unwrap(),
                false,
            )])
            .with_ports(vec![
                ContainerPort::new(8080, 18080, ContainerPortProtocol::Tcp).unwrap(),
            ])
            .with_capabilities(vec![ContainerCapability::NetBindService]);
        let mut runtime = RuntimeDescriptor::container();
        runtime.add_service(service).unwrap();
        runtime
            .add_entrypoint(RuntimeEntrypoint::container_endpoint_for_service(
                RuntimeEntrypointId::parse("main").unwrap(),
                RuntimeEntrypointId::parse("app").unwrap(),
                RuntimeEndpointId::parse("web").unwrap(),
                ContainerHttpEndpoint::http(8080, "/", None).unwrap(),
            ))
            .unwrap();
        let manifest = AppManifest::new(
            AppId::parse("app.stack").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Stack",
            runtime,
        )
        .unwrap();
        let app = InstalledApp::create(manifest, &AppManifestValidator::new()).unwrap();
        let fields = encode_spec(&app, None, true, true, 0).unwrap();
        let spec = parse_spec(&fields).unwrap();
        assert_eq!(spec.runtime().services().len(), 1);
        let service = &spec.runtime().services()[0];
        assert_eq!(service.id().as_str(), "app");
        assert_eq!(service.ports()[0].host(), 18080);
        assert!(service.has_capability(ContainerCapability::NetBindService));
        let (_, http) = spec.runtime().container_http_endpoint().unwrap();
        assert_eq!(http.port(), 8080);
        let endpoint = spec
            .runtime()
            .entrypoints()
            .iter()
            .find_map(|entrypoint| entrypoint.target().endpoint())
            .unwrap();
        assert_eq!(endpoint.service().unwrap().as_str(), "app");
    }

    #[test]
    fn permits_only_owner_or_owner_group_socket_access() {
        let owner_only =
            UnixRuntimeControlServerConfig::new("/run/rumahl/control.sock", 1000).unwrap();
        assert_eq!(owner_only.socket_mode(), 0o600);
        let shared = owner_only.with_socket_mode(0o660).unwrap();
        assert_eq!(shared.socket_mode(), 0o660);
        assert_eq!(
            UnixRuntimeControlServerConfig::new("/run/rumahl/control.sock", 1000)
                .unwrap()
                .with_socket_mode(0o666)
                .unwrap_err(),
            UnixRuntimeControlServerConfigError::InvalidSocketMode
        );
    }

    #[test]
    fn reads_usage_only_for_the_active_installation() {
        let root = test_root();
        let path = root.join("control.sock");
        let server = UnixRuntimeControlServer::bind(
            UnixRuntimeControlServerConfig::new(&path, current_uid()).unwrap(),
            Arc::new(MemoryTarget::default()),
        )
        .unwrap();
        let worker = thread::spawn(move || {
            for _ in 0..4 {
                server.serve_once().unwrap();
            }
        });
        let provider = UnixAppRuntimeProvider::new(
            UnixAppRuntimeProviderConfig::new(&path, current_uid()).unwrap(),
        );
        let app = installed_app(AppVersion::new(1, 0, 0));
        provider.prepare_installation(&app).unwrap();
        provider.activate_installation(&app).unwrap();
        assert_eq!(
            provider.usage(app.installation_id()).unwrap(),
            Some(rumahl_core::RuntimeUsage {
                cpu_percent: 12.5,
                memory_bytes: 4096
            })
        );
        assert_eq!(provider.usage(&InstallationId::new()).unwrap(), None);
        worker.join().unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn streams_progress_frames_before_the_final_control_response() {
        let root = test_root();
        let path = root.join("control.sock");
        let server = UnixRuntimeControlServer::bind(
            UnixRuntimeControlServerConfig::new(&path, current_uid()).unwrap(),
            Arc::new(MemoryTarget::default()),
        )
        .unwrap();
        let worker = thread::spawn(move || {
            for _ in 0..2 {
                server.serve_once().unwrap();
            }
        });
        let provider = UnixAppRuntimeProvider::new(
            UnixAppRuntimeProviderConfig::new(&path, current_uid()).unwrap(),
        );
        let app = installed_app(AppVersion::new(1, 0, 0));
        let seen = Arc::new(Mutex::new(Vec::<(u8, String)>::new()));
        let prepare_seen = Arc::clone(&seen);
        provider
            .prepare_installation_with_flags_progress(
                &app,
                RuntimeSpecFlags::default(),
                Some(Arc::new(move |percent, detail| {
                    prepare_seen
                        .lock()
                        .unwrap()
                        .push((percent, detail.to_owned()));
                })),
            )
            .unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                (37, "Downloading app image (4/9 layers)".to_owned()),
                (82, "Creating app container".to_owned()),
            ]
        );
        let activate_seen = Arc::clone(&seen);
        provider
            .activate_installation_with_flags_progress(
                &app,
                RuntimeSpecFlags::default(),
                Some(Arc::new(move |percent, detail| {
                    activate_seen
                        .lock()
                        .unwrap()
                        .push((percent, detail.to_owned()));
                })),
            )
            .unwrap();
        assert!(seen.lock().unwrap().contains(&(
            64,
            "Waiting for the app to respond (2 s): connection refused".to_owned()
        )));
        worker.join().unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn waits_for_target_completion_beyond_request_timeout() {
        let root = test_root();
        let path = root.join("control.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            assert!(matches!(
                parse_request(&mut stream).unwrap(),
                ParsedRequest::State(_)
            ));
            // Simulate target work exceeding the old five-second client limit.
            thread::sleep(Duration::from_secs(6));
            write_response(
                &mut stream,
                RuntimeControlTargetOutcome::Accepted {
                    state: AppRuntimeInstallationState::Prepared,
                    changed: false,
                },
            )
            .unwrap();
        });
        let provider = UnixAppRuntimeProvider::new(
            UnixAppRuntimeProviderConfig::new(&path, current_uid()).unwrap(),
        );
        assert_eq!(
            provider.installation_state(&InstallationId::new()).unwrap(),
            AppRuntimeInstallationState::Prepared
        );
        server.join().unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn explicit_response_timeout_still_bounds_a_stalled_target() {
        let root = test_root();
        let path = root.join("control.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let (release, wait) = std::sync::mpsc::channel();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            assert!(matches!(
                parse_request(&mut stream).unwrap(),
                ParsedRequest::State(_)
            ));
            // Keep the socket open without replying until the client times out.
            wait.recv_timeout(Duration::from_secs(2)).unwrap();
        });
        let provider = UnixAppRuntimeProvider::new(
            UnixAppRuntimeProviderConfig::with_timeout(
                &path,
                current_uid(),
                Duration::from_millis(50),
            )
            .unwrap(),
        );
        let result = provider.installation_state(&InstallationId::new());
        release.send(()).unwrap();
        server.join().unwrap();
        assert!(
            matches!(result, Err(UnixAppRuntimeProviderError::Read(error))
            if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut))
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn reads_the_private_container_endpoint() {
        let root = test_root();
        let socket_path = root.join("control.sock");
        let target = Arc::new(MemoryTarget::default());
        let server = UnixRuntimeControlServer::bind(
            UnixRuntimeControlServerConfig::new(&socket_path, current_uid()).unwrap(),
            Arc::clone(&target),
        )
        .unwrap();
        let server_thread = thread::spawn(move || {
            for _ in 0..3 {
                server.serve_once().unwrap();
            }
        });
        let provider = UnixAppRuntimeProvider::new(
            UnixAppRuntimeProviderConfig::new(&socket_path, current_uid()).unwrap(),
        );
        let app = installed_app(AppVersion::new(1, 0, 0));
        provider.prepare_installation(&app).unwrap();
        provider.activate_installation(&app).unwrap();
        let endpoint = provider.endpoint(app.installation_id()).unwrap().unwrap();
        assert_eq!(endpoint.to_string(), "172.30.0.2:8080");
        server_thread.join().unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn controls_runtime_through_authenticated_replay_safe_server() {
        let root = test_root();
        let socket_path = root.join("control.sock");
        let target = Arc::new(MemoryTarget::default());
        let server = UnixRuntimeControlServer::bind(
            UnixRuntimeControlServerConfig::new(&socket_path, current_uid()).unwrap(),
            Arc::clone(&target),
        )
        .unwrap();
        let server_thread = thread::spawn(move || {
            for _ in 0..8 {
                server.serve_once().unwrap();
            }
        });
        let provider = UnixAppRuntimeProvider::new(
            UnixAppRuntimeProviderConfig::new(&socket_path, current_uid()).unwrap(),
        );
        let app = installed_app(AppVersion::new(1, 0, 0));

        assert_eq!(
            provider.installation_state(app.installation_id()).unwrap(),
            AppRuntimeInstallationState::Absent
        );
        provider.prepare_installation(&app).unwrap();
        provider.prepare_installation(&app).unwrap();
        assert_eq!(
            provider.installation_state(app.installation_id()).unwrap(),
            AppRuntimeInstallationState::Prepared
        );
        provider.activate_installation(&app).unwrap();
        provider.activate_installation(&app).unwrap();
        assert!(
            provider
                .deactivate_installation(app.installation_id())
                .unwrap()
        );
        assert!(provider.remove_installation(app.installation_id()).unwrap());

        server_thread.join().unwrap();
        assert!(target.runtime.lock().unwrap().is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_conflicting_runtime_for_same_installation() {
        let root = test_root();
        let socket_path = root.join("control.sock");
        let target = Arc::new(MemoryTarget::default());
        let server = UnixRuntimeControlServer::bind(
            UnixRuntimeControlServerConfig::new(&socket_path, current_uid()).unwrap(),
            Arc::clone(&target),
        )
        .unwrap();
        let server_thread = thread::spawn(move || {
            server.serve_once().unwrap();
            server.serve_once().unwrap();
        });
        let provider = UnixAppRuntimeProvider::new(
            UnixAppRuntimeProviderConfig::new(&socket_path, current_uid()).unwrap(),
        );
        let app = installed_app(AppVersion::new(1, 0, 0));
        provider.prepare_installation(&app).unwrap();

        let mut conflicting_fields = encode_spec(&app, None, false, false, 0).unwrap();
        conflicting_fields[3] = AppVersion::new(2, 0, 0).to_string().into_bytes();
        let error = provider
            .exchange(OP_PREPARE, &conflicting_fields)
            .unwrap_err();

        assert!(matches!(
            error,
            UnixAppRuntimeProviderError::ConflictingReplay
        ));
        server_thread.join().unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_unexpected_supervisor_uid_before_sending_request() {
        let root = test_root();
        let socket_path = root.join("control.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();
        let server_thread = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            stream.read_to_end(&mut request).unwrap();
            request
        });
        let unexpected_uid = current_uid().checked_add(1).unwrap();
        let provider = UnixAppRuntimeProvider::new(
            UnixAppRuntimeProviderConfig::new(&socket_path, unexpected_uid).unwrap(),
        );

        let error = provider
            .installation_state(&InstallationId::new())
            .unwrap_err();

        assert!(matches!(
            error,
            UnixAppRuntimeProviderError::UnexpectedPeerUid { .. }
        ));
        assert!(server_thread.join().unwrap().is_empty());
        fs::remove_dir_all(root).unwrap();
    }
}
