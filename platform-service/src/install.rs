//! Verified package installation for the platform service.
//!
//! The platform service owns account/app state and the runtime-control channel,
//! but deliberately has no Docker access. Image import is delegated to the
//! Docker-capable runtime supervisor over an authenticated Unix socket.

use std::convert::Infallible;
use std::env;
use std::error::Error;
use std::fmt;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rumahl_app_operations::{AppOperationObserver, AppOperationRunner, AppRuntimeServices};
use rumahl_core::{
    APP_NETWORK_PERMISSION, AccountStateRepository, AppOperationResource,
    AppRuntimeInstallationState, AppRuntimeProvider, AppVersion, GrantAuthority, GrantIssuerPolicy, Identity, InMemoryGrantStore,
    InstallationId, InstalledApp, PermissionId, PermissionScope, PlatformRecovery,
    PlatformSnapshot, PlatformSnapshotRepository, PlatformState, ResourceRef, RuntimeEntrypointId,
    RuntimeKind, RuntimeLifecycle, RuntimeLogPage, RuntimeLogQuery, RuntimeProgressReporter,
    UserIdentity, UserRole,
};
use rumahl_oidc_provider::InstalledAppOriginResolver;
use rumahl_persistence_sqlite::{
    LocalFieldKeyProvider, SecretEncryptionKeyId, SqliteAccountStateRepository,
    SqliteAppDatabaseProvider, SqliteAppOperationRepository, SqliteAppSettings,
    SqliteOidcClientRepository, SqliteSecretStore, SqliteSnapshotRepository,
};
use rumahl_platform_buildroot::{
    PackageImportError, PackageImporter, PackageImporterConfig, PackageImporterConfigError,
    RuntimeSpecFlags, SharedServiceBinding, Tpm2Authorization, Tpm2Object, Tpm2SealedKey,
    Tpm2UnsealKeyProvider, UnixAppRuntimeProvider, UnixAppRuntimeProviderConfig,
    UnixAppRuntimeProviderError, UnixDockerImageImporter, UnixDockerImageImporterConfig,
    UnixRuntimeSecretDelivery, UnixRuntimeSecretDeliveryConfig,
};

/// Routes app runtime operations: container apps use the supervisor, static web
/// apps have no external runtime and are accepted as a no-op.
struct PlatformRuntimeProvider {
    supervisor: UnixAppRuntimeProvider,
    storage: Option<(PathBuf, QuotaSource)>,
    channel: Option<std::sync::Arc<crate::channel::ChannelTokens>>,
    endpoint_ports: Option<std::sync::Arc<crate::app_ports::BrokerAppPorts>>,
    /// Live resolver for the persistent per-app cgroup memory budget.
    memory_limit: Option<std::sync::Arc<dyn Fn(&InstallationId) -> u64 + Send + Sync>>,
    /// State directory containing `platform.sqlite` for shared provider lookup.
    platform_state_dir: Option<PathBuf>,
    /// Persisted manifest settings, used to inject declared environment
    /// variables into container apps.
    settings: Option<std::sync::Arc<SqliteAppSettings>>,
    /// Native and upstream apps are installed as verified artifacts/rootfs;
    /// their process lifecycle is owned by the OS service manager or the
    /// stream supervisor, so the app runtime only records state here.
    native:
        std::sync::Mutex<std::collections::HashMap<InstallationId, AppRuntimeInstallationState>>,
}

/// Where the per-app storage quota comes from: a fixed deployment value or a
/// live policy the administrator can change while the platform runs.
enum QuotaSource {
    Fixed(u64),
    Live(std::sync::Arc<dyn Fn() -> u64 + Send + Sync>),
}

impl QuotaSource {
    fn configured(&self) -> u64 {
        match self {
            Self::Fixed(quota) => *quota,
            Self::Live(resolve) => resolve(),
        }
    }

    /// Whether `used` bytes exceed the effective budget. Live policy budgets
    /// grow dynamically with usable free space on the data volume; the OS
    /// reserve and global disk warnings stay the capacity guard. A fixed
    /// deployment override keeps its exact ceiling.
    fn exceeded(&self, root: &Path, used: u64) -> bool {
        match self {
            Self::Fixed(quota) => used >= *quota,
            Self::Live(_) => {
                let quota = rumahl_platform_web::app_storage::effective_app_storage_quota_at(
                    root,
                    self.configured(),
                    used,
                );
                used > quota
            }
        }
    }
}

#[derive(Debug)]
pub enum PlatformRuntimeError {
    Supervisor(UnixAppRuntimeProviderError),
    /// The app's private data has reached its quota; the OS refuses to start
    /// it rather than letting it grow without bound.
    QuotaExceeded,
    /// The app's private data usage could not be measured. This is a transient
    /// I/O or permission problem, not proof that a quota was reached.
    StorageUnavailable,
    /// The app's private data directory cannot be prepared for the container.
    AppData(std::io::Error),
    /// Native/upstream runtime state is unavailable.
    StateUnavailable,
    /// A container endpoint could not be discovered or published to nginx.
    EndpointUnavailable,
}

impl fmt::Display for PlatformRuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Supervisor(error) => write!(f, "runtime supervisor failed: {error}"),
            Self::QuotaExceeded => write!(f, "the app's data limit was reached"),
            Self::StorageUnavailable => {
                write!(f, "the app's data usage could not be measured")
            }
            Self::AppData(error) => write!(f, "app data directory is unavailable: {error}"),
            Self::StateUnavailable => write!(f, "native runtime state is unavailable"),
            Self::EndpointUnavailable => {
                write!(f, "the container HTTP endpoint is not reachable")
            }
        }
    }
}

impl Error for PlatformRuntimeError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Supervisor(error) => Some(error),
            Self::QuotaExceeded
            | Self::StorageUnavailable
            | Self::StateUnavailable
            | Self::EndpointUnavailable => None,
            Self::AppData(error) => Some(error),
        }
    }
}

/// Deterministic session credential shared with the Hermes container and its
/// nginx upstream. The browser never sees it: nginx overrides the header on
/// every authorized request.
fn hermes_dashboard_session_token(installation: &InstallationId) -> String {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(format!(
        "rumahl-hermes-dashboard-session-token-v1:{installation}"
    ));
    let mut token = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut token, "{byte:02x}");
    }
    token
}

impl PlatformRuntimeProvider {
    fn new(supervisor: UnixAppRuntimeProvider) -> Self {
        Self {
            supervisor,
            storage: None,
            channel: None,
            endpoint_ports: None,
            memory_limit: None,
            platform_state_dir: None,
            settings: None,
            native: std::sync::Mutex::new(std::collections::HashMap::new()),
        }
    }

    fn with_platform_state_dir(mut self, state_dir: PathBuf) -> Self {
        self.platform_state_dir = Some(state_dir);
        self
    }

    fn with_app_settings(mut self, settings: std::sync::Arc<SqliteAppSettings>) -> Self {
        self.settings = Some(settings);
        self
    }

    fn base_runtime_spec_flags(&self, app: &InstalledApp) -> RuntimeSpecFlags {
        let memory_limit_bytes = self
            .memory_limit
            .as_ref()
            .map(|resolve| resolve(app.identity().installation_id()))
            .unwrap_or(0);
        let environment = self
            .platform_state_dir
            .as_ref()
            .map(|state_dir| {
                crate::app_environment::effective_environment(
                    app.manifest(),
                    app.identity().installation_id(),
                    self.settings.as_deref(),
                    state_dir,
                )
            })
            .unwrap_or_default();
        let service_ports = self
            .platform_state_dir
            .as_ref()
            .map(|state_dir| {
                let reserved = self
                    .endpoint_ports
                    .as_ref()
                    .map(|ports| ports.reserved_ports())
                    .unwrap_or_else(crate::app_ports::reserved_ports_from_env);
                match crate::app_service_ports::effective_ports(app, state_dir, &reserved) {
                    Ok(ports) => ports
                        .into_iter()
                        .map(|port| (port.key, port.host_port))
                        .collect(),
                    Err(error) => {
                        eprintln!(
                            "rumahl platform: could not assign app ports for {}: {}",
                            app.identity().app_id(),
                            error.code
                        );
                        Vec::new()
                    }
                }
            })
            .unwrap_or_default();
        RuntimeSpecFlags {
            network_egress: app.manifest().permission_requests().iter().any(|request| {
                matches!(
                    request.permission().as_str(),
                    APP_NETWORK_PERMISSION
                        | rumahl_core::NETWORK_PRIVATE_PERMISSION
                        | rumahl_core::NETWORK_INTERNAL_PERMISSION
                )
            }),
            always_on: self
                .platform_state_dir
                .as_ref()
                .map(|state_dir| {
                    crate::app_lifecycle::resolve(
                        app.manifest().lifecycle(),
                        state_dir,
                        &app.identity().installation_id().to_string(),
                    )
                })
                .unwrap_or_else(|| app.manifest().lifecycle())
                == RuntimeLifecycle::AlwaysOn,
            memory_limit_bytes,
            shared_services: Vec::new(),
            environment,
            service_ports,
        }
    }

    fn runtime_spec_flags(&self, app: &InstalledApp) -> RuntimeSpecFlags {
        let mut flags = self.base_runtime_spec_flags(app);
        flags.shared_services = self.resolve_shared_services(app);
        flags
    }

    /// Selects installed compatible shared service providers for the app's
    /// shareable services. A running provider is preferred, then the newest
    /// installed version satisfying any `minVersion`/`fixedVersion` constraint.
    fn resolve_shared_services(&self, app: &InstalledApp) -> Vec<SharedServiceBinding> {
        let Some(state_dir) = self.platform_state_dir.as_ref() else {
            return Vec::new();
        };
        let Some(snapshot) = SqliteSnapshotRepository::open(state_dir.join("platform.sqlite"))
            .ok()
            .and_then(|repository| repository.load().ok())
            .flatten()
        else {
            return Vec::new();
        };
        let apps = snapshot
            .installed_apps()
            .iter()
            .map(|entry| entry.installed_app().clone())
            .collect::<Vec<_>>();
        let mut bindings = Vec::new();
        for service in app.manifest().runtime().services() {
            let Some(kind) = service.service_kind() else {
                continue;
            };
            if service.sharing() == rumahl_core::ServiceSharing::Unsupported {
                continue;
            }
            // A service provider always runs its own implementation; it never
            // replaces its service with another provider of the same kind.
            if app
                .manifest()
                .service_provider()
                .is_some_and(|provider| provider.kind() == kind)
            {
                continue;
            }
            let mut candidates: Vec<(bool, AppVersion, &InstalledApp, RuntimeEntrypointId)> =
                Vec::new();
            for provider_app in &apps {
                if provider_app.identity().installation_id()
                    == app.identity().installation_id()
                {
                    continue;
                }
                let Some(provider) = provider_app.manifest().service_provider() else {
                    continue;
                };
                if provider.kind() != kind {
                    continue;
                }
                if !provider_version_matches(service, provider_app.manifest().version()) {
                    continue;
                }
                let Some(provider_service) = provider_app
                    .manifest()
                    .runtime()
                    .services()
                    .iter()
                    .find(|candidate| {
                        candidate.service_kind() == Some(kind)
                            && candidate.sharing() != rumahl_core::ServiceSharing::Unsupported
                    })
                else {
                    continue;
                };
                let active = matches!(
                    self.supervisor
                        .installation_state(provider_app.identity().installation_id()),
                    Ok(AppRuntimeInstallationState::Active)
                );
                candidates.push((
                    active,
                    provider_app.manifest().version().clone(),
                    provider_app,
                    provider_service.id().clone(),
                ));
            }
            candidates.sort_by(|left, right| {
                right
                    .0
                    .cmp(&left.0)
                    .then_with(|| compare_app_versions(&right.1, &left.1))
            });
            for (active, _, provider_app, provider_service) in candidates {
                if !active {
                    let provider_flags = self.base_runtime_spec_flags(provider_app);
                    if self
                        .supervisor
                        .prepare_installation_with_flags_progress(
                            provider_app,
                            provider_flags.clone(),
                            None,
                        )
                        .is_err()
                        || self
                            .supervisor
                            .activate_installation_with_flags_progress(
                                provider_app,
                                provider_flags,
                                None,
                            )
                            .is_err()
                    {
                        continue;
                    }
                }
                bindings.push(SharedServiceBinding::new(
                    service.id().clone(),
                    *provider_app.identity().installation_id(),
                    provider_service,
                ));
                break;
            }
        }
        bindings
    }

    fn with_memory_limit_resolver(
        mut self,
        resolve: std::sync::Arc<dyn Fn(&InstallationId) -> u64 + Send + Sync>,
    ) -> Self {
        self.memory_limit = Some(resolve);
        self
    }

    /// Publishes a container app's discovered private endpoint to the root
    /// broker, which rewrites the installation's nginx server block.
    fn with_endpoint_ports(
        mut self,
        ports: std::sync::Arc<crate::app_ports::BrokerAppPorts>,
    ) -> Self {
        self.endpoint_ports = Some(ports);
        self
    }

    fn publish_endpoint(&self, app: &InstalledApp) -> Result<(), PlatformRuntimeError> {
        if app.manifest().runtime().container_http_endpoint().is_none() {
            return Ok(());
        }
        let Some(ports) = self.endpoint_ports.as_ref() else {
            // Development without the root broker keeps the runtime installed
            // but does not invent a public route.
            return Ok(());
        };
        let installation = *app.identity().installation_id();
        let mut endpoint = None;
        let mut last_error = None;
        for attempt in 0..3u64 {
            match self.supervisor.endpoint(&installation) {
                Ok(Some(address)) => {
                    endpoint = Some(address);
                    break;
                }
                Ok(None) => last_error = Some(PlatformRuntimeError::EndpointUnavailable),
                Err(error) => last_error = Some(PlatformRuntimeError::Supervisor(error)),
            }
            if attempt < 2 {
                std::thread::sleep(std::time::Duration::from_millis(500 * (attempt + 1)));
            }
        }
        let endpoint = endpoint
            .ok_or_else(|| last_error.unwrap_or(PlatformRuntimeError::EndpointUnavailable))?;
        let token = (app.identity().app_id().as_str() == "com.nousresearch.hermes.server")
            .then(|| hermes_dashboard_session_token(&installation));
        let accepted = if let Some(token) = token.as_deref() {
            ports.set_upstream_with_header(
                &installation.to_string(),
                &endpoint.host().to_string(),
                endpoint.port(),
                Some(("X-Hermes-Session-Token", token)),
            )
        } else {
            ports.set_upstream(
                &installation.to_string(),
                &endpoint.host().to_string(),
                endpoint.port(),
            )
        };
        if !accepted {
            return Err(PlatformRuntimeError::EndpointUnavailable);
        }
        Ok(())
    }

    /// Enforces a fixed per-app storage quota before a container app starts.
    fn with_storage_quota(mut self, root: PathBuf, quota: u64) -> Self {
        self.storage = Some((root, QuotaSource::Fixed(quota)));
        self
    }

    /// Enforces a live per-app storage quota, resolved before every start so a
    /// policy change applies without a platform restart.
    fn with_storage_quota_resolver(
        mut self,
        root: PathBuf,
        resolve: std::sync::Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Self {
        self.storage = Some((root, QuotaSource::Live(resolve)));
        self
    }

    /// Publishes the per-installation channel token into the app's data
    /// directory before the container starts.
    fn with_channel(mut self, channel: std::sync::Arc<crate::channel::ChannelTokens>) -> Self {
        self.channel = Some(channel);
        self
    }

    /// Creates the private data directory (traversable by the supervisor's
    /// group) and hands the app its channel descriptor. The supervisor mounts
    /// the directory at `/data`, so both steps must happen before prepare.
    fn prepare_app_storage(&self, app: &InstalledApp) -> Result<(), PlatformRuntimeError> {
        let Some((root, _)) = self.storage.as_ref() else {
            return Ok(());
        };
        let identity = app.identity();
        let directory = root.join(identity.app_id().as_str());
        let has_services = app.manifest().runtime().has_services();
        let mode = if has_services { 0o2770 } else { 0o750 };
        crate::channel::create_private_directory(&directory, mode)
            .map_err(PlatformRuntimeError::AppData)?;
        if has_services {
            // Service stacks create their per-service volume directories as
            // the runtime supervisor account. Keep the app directory group
            // writable and inheriting the parent's apps group even for
            // directories created before this rule existed.
            use std::os::unix::fs::MetadataExt;
            if let (Ok(parent), Ok(created)) = (
                std::fs::symlink_metadata(root),
                std::fs::symlink_metadata(&directory),
            ) && created.gid() != parent.gid()
            {
                let _ = std::os::unix::fs::chown(&directory, None, Some(parent.gid()));
            }
        }
        if let Some(channel) = self.channel.as_ref() {
            let installation = *identity.installation_id();
            match channel.issue(installation) {
                Ok(token) => {
                    if let Err(error) =
                        crate::channel::publish_app_material(&directory, installation, &token)
                    {
                        // The app still starts; without material the channel
                        // stays closed instead of becoming unauthenticated.
                        eprintln!("rumahl platform: app channel material unavailable: {error}");
                    }
                }
                Err(error) => {
                    eprintln!("rumahl platform: app channel token unavailable: {error}");
                }
            }
        }
        Ok(())
    }

    fn is_web(app: &InstalledApp) -> bool {
        app.manifest().runtime().kind() == RuntimeKind::Web
    }

    fn is_native(app: &InstalledApp) -> bool {
        app.manifest().runtime().kind() == RuntimeKind::Native
    }

    fn is_upstream(app: &InstalledApp) -> bool {
        app.manifest().runtime().kind() == RuntimeKind::Upstream
    }

    /// Native apps are managed by the OS service manager, so the in-memory
    /// runtime table starts empty in every process. Rebuild it from the
    /// recovered snapshot; otherwise an uninstall would fall through to the
    /// container supervisor and fail on a missing control socket.
    fn restore_native(&self, state: &PlatformState) {
        let Ok(mut native) = self.native.lock() else {
            return;
        };
        for app in state.installed_apps().apps() {
            if Self::is_native(app) || Self::is_upstream(app) {
                native
                    .entry(*app.installation_id())
                    .or_insert(AppRuntimeInstallationState::Prepared);
            }
        }
    }

    fn set_native_state(
        &self,
        installation_id: &InstallationId,
        state: AppRuntimeInstallationState,
    ) -> Result<(), PlatformRuntimeError> {
        self.native
            .lock()
            .map_err(|_| PlatformRuntimeError::StateUnavailable)?
            .insert(*installation_id, state);
        Ok(())
    }

    fn within_quota(&self, app: &InstalledApp) -> Result<(), PlatformRuntimeError> {
        let Some((root, quota)) = self.storage.as_ref() else {
            return Ok(());
        };
        if quota.configured() == 0 {
            return Err(PlatformRuntimeError::QuotaExceeded);
        }
        let directory = root.join(app.identity().app_id().as_str());
        // A new installation has no directory yet. Every other measurement
        // failure must block startup, including an unreadable or oversized tree.
        match std::fs::symlink_metadata(&directory) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err(PlatformRuntimeError::StorageUnavailable),
            Ok(_) => {}
        }
        match crate::apps::measure_app_storage_usage(root, app.identity().app_id().as_str()) {
            Ok(used) if quota.exceeded(root, used) => Err(PlatformRuntimeError::QuotaExceeded),
            Ok(_) => Ok(()),
            Err(_) => Err(PlatformRuntimeError::StorageUnavailable),
        }
    }
}

impl PlatformRuntimeProvider {
    fn prepare_installation_progress(
        &self,
        app: &InstalledApp,
        progress: Option<RuntimeProgressReporter>,
    ) -> Result<(), PlatformRuntimeError> {
        if Self::is_web(app) {
            return Ok(());
        }
        if Self::is_native(app) || Self::is_upstream(app) {
            return self
                .set_native_state(app.installation_id(), AppRuntimeInstallationState::Prepared);
        }
        self.within_quota(app)?;
        self.prepare_app_storage(app)?;
        self.supervisor
            .prepare_installation_with_flags_progress(app, self.runtime_spec_flags(app), progress)
            .map_err(PlatformRuntimeError::Supervisor)
    }

    fn activate_installation_progress(
        &self,
        app: &InstalledApp,
        progress: Option<RuntimeProgressReporter>,
    ) -> Result<(), PlatformRuntimeError> {
        if Self::is_web(app) {
            return Ok(());
        }
        if Self::is_native(app) || Self::is_upstream(app) {
            return self
                .set_native_state(app.installation_id(), AppRuntimeInstallationState::Active);
        }
        // Activation must always reconcile the prepared runtime with the
        // current specification. After an OS or app update the persisted
        // containers may still carry an older runtime specification; the
        // supervisor then replaces those disposable containers while keeping
        // the persistent /apps volumes before starting the app.
        let flags = self.runtime_spec_flags(app);
        self.supervisor
            .prepare_installation_with_flags_progress(app, flags.clone(), None)
            .map_err(PlatformRuntimeError::Supervisor)?;
        self.supervisor
            .activate_installation_with_flags_progress(app, flags, progress)
            .map_err(PlatformRuntimeError::Supervisor)?;
        if let Err(error) = self.publish_endpoint(app) {
            let _ = self
                .supervisor
                .deactivate_installation(app.identity().installation_id());
            return Err(error);
        }
        Ok(())
    }
}

impl AppRuntimeProvider for PlatformRuntimeProvider {
    type Error = PlatformRuntimeError;

    fn prepare_installation(&self, app: &InstalledApp) -> Result<(), Self::Error> {
        self.prepare_installation_progress(app, None)
    }

    fn prepare_installation_with_progress(
        &self,
        app: &InstalledApp,
        progress: &RuntimeProgressReporter,
    ) -> Result<(), Self::Error> {
        self.prepare_installation_progress(app, Some(progress.clone()))
    }

    fn activate_installation(&self, app: &InstalledApp) -> Result<(), Self::Error> {
        self.activate_installation_progress(app, None)
    }

    fn activate_installation_with_progress(
        &self,
        app: &InstalledApp,
        progress: &RuntimeProgressReporter,
    ) -> Result<(), Self::Error> {
        self.activate_installation_progress(app, Some(progress.clone()))
    }

    fn installation_state(
        &self,
        installation_id: &rumahl_core::InstallationId,
    ) -> Result<AppRuntimeInstallationState, Self::Error> {
        if let Some(state) = self
            .native
            .lock()
            .map_err(|_| PlatformRuntimeError::StateUnavailable)?
            .get(installation_id)
            .copied()
        {
            return Ok(state);
        }
        self.supervisor
            .installation_state(installation_id)
            .map_err(PlatformRuntimeError::Supervisor)
    }

    fn deactivate_installation(
        &self,
        installation_id: &rumahl_core::InstallationId,
    ) -> Result<bool, Self::Error> {
        if let Some(state) = self
            .native
            .lock()
            .map_err(|_| PlatformRuntimeError::StateUnavailable)?
            .get_mut(installation_id)
        {
            let changed = *state == AppRuntimeInstallationState::Active;
            *state = AppRuntimeInstallationState::Prepared;
            return Ok(changed);
        }
        self.supervisor
            .deactivate_installation(installation_id)
            .map_err(PlatformRuntimeError::Supervisor)
    }

    fn usage(
        &self,
        installation_id: &rumahl_core::InstallationId,
    ) -> Result<Option<rumahl_core::RuntimeUsage>, Self::Error> {
        self.supervisor
            .usage(installation_id)
            .map_err(PlatformRuntimeError::Supervisor)
    }

    fn update_memory_limit(
        &self,
        app: &InstalledApp,
        limit_bytes: u64,
    ) -> Result<(), Self::Error> {
        if app.manifest().runtime().kind() != RuntimeKind::Container {
            return Ok(());
        }
        let installation = app.identity().installation_id();
        let state = self
            .supervisor
            .installation_state(installation)
            .map_err(PlatformRuntimeError::Supervisor)?;
        if state == AppRuntimeInstallationState::Absent {
            // Nothing is running yet; the persisted limit is picked up by the
            // next prepare/activate call.
            return Ok(());
        }
        let mut flags = self.runtime_spec_flags(app);
        flags.memory_limit_bytes = limit_bytes;
        // The unchanged spec fingerprint matches the existing containers;
        // the Docker target only applies the new cgroup memory limit live.
        self.supervisor
            .prepare_installation_with_flags_progress(app, flags, None)
            .map_err(PlatformRuntimeError::Supervisor)
    }

    fn logs(
        &self,
        installation_id: &rumahl_core::InstallationId,
        query: &RuntimeLogQuery,
    ) -> Result<Option<RuntimeLogPage>, Self::Error> {
        if self
            .native
            .lock()
            .map_err(|_| PlatformRuntimeError::StateUnavailable)?
            .contains_key(installation_id)
        {
            return Ok(None);
        }
        self.supervisor
            .logs(installation_id, query)
            .map(Some)
            .map_err(PlatformRuntimeError::Supervisor)
    }

    fn remove_installation(
        &self,
        installation_id: &rumahl_core::InstallationId,
    ) -> Result<bool, Self::Error> {
        if self
            .native
            .lock()
            .map_err(|_| PlatformRuntimeError::StateUnavailable)?
            .remove(installation_id)
            .is_some()
        {
            return Ok(true);
        }
        let removed = self
            .supervisor
            .remove_installation(installation_id)
            .map_err(PlatformRuntimeError::Supervisor)?;
        if let Some(channel) = self.channel.as_ref() {
            channel.revoke(installation_id);
        }
        if let Some(ports) = self.endpoint_ports.as_ref() {
            let _ = ports.release(&installation_id.to_string());
        }
        Ok(removed)
    }
}

/// Derives an installed app's origin from its installation host.
pub struct InstallationHostOriginResolver {
    suffix: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallationHostOriginError {
    InvalidSuffix,
}

#[derive(Debug)]
pub enum InstallError {
    MissingEnv(&'static str),
    InvalidEnv(&'static str),
    Io(io::Error),
    Provider(Box<dyn Error + Send + Sync + 'static>),
    Importer(PackageImporterConfigError),
    Import(PackageImportError),
    Recovery(Box<dyn Error + Send + Sync + 'static>),
}

impl InstallError {
    fn provider(error: impl Error + Send + Sync + 'static) -> Self {
        Self::Provider(Box::new(error))
    }
}

impl InstallationHostOriginResolver {
    pub fn new(suffix: impl Into<String>) -> Result<Self, InstallationHostOriginError> {
        let suffix = suffix.into();
        if !valid_host_suffix(&suffix) {
            return Err(InstallationHostOriginError::InvalidSuffix);
        }
        Ok(Self { suffix })
    }

    pub fn suffix(&self) -> &str {
        &self.suffix
    }
}

impl InstalledAppOriginResolver for InstallationHostOriginResolver {
    type Error = Infallible;

    fn resolve_origin(
        &self,
        app: &InstalledApp,
        _entrypoint: &RuntimeEntrypointId,
    ) -> Result<String, Self::Error> {
        Ok(format!("https://{}.{}", app.installation_id(), self.suffix))
    }
}

/// Explicit configuration for a package installation.
struct InstallConfig {
    runtime_uid: u32,
    control_socket: PathBuf,
    secret_socket: PathBuf,
    image_socket: PathBuf,
    trust_store: PathBuf,
    tpm_executable: PathBuf,
    secret_key_id: SecretEncryptionKeyId,
    secret_key_object: Tpm2Object,
    secret_key_policy_session: Option<PathBuf>,
    system_trust_store: Option<PathBuf>,
    native_root: Option<PathBuf>,
    app_host_suffix: String,
}

impl InstallConfig {
    fn from_env() -> Result<Self, InstallError> {
        let secret_key_id = SecretEncryptionKeyId::parse(required("RUMAHL_SECRET_KEY_ID")?)
            .map_err(|_| InstallError::InvalidEnv("RUMAHL_SECRET_KEY_ID"))?;
        let secret_key_policy_session = match env::var("RUMAHL_SECRET_KEY_POLICY_SESSION") {
            Ok(path) if !path.is_empty() => Some(PathBuf::from(path)),
            _ => None,
        };
        let system_trust_store = match env::var("RUMAHL_SYSTEM_TRUST_STORE") {
            Ok(path) if !path.is_empty() => Some(PathBuf::from(path)),
            _ => None,
        };
        let native_root = match env::var("RUMAHL_NATIVE_APP_ROOT") {
            Ok(path) if !path.is_empty() => Some(PathBuf::from(path)),
            _ => None,
        };
        Ok(Self {
            runtime_uid: required_u32("RUMAHL_RUNTIME_UID")?,
            control_socket: required_path("RUMAHL_RUNTIME_CONTROL_SOCKET")?,
            secret_socket: required_path("RUMAHL_RUNTIME_SECRET_SOCKET")?,
            image_socket: required_path("RUMAHL_RUNTIME_IMAGE_SOCKET")?,
            trust_store: required_path("RUMAHL_PACKAGE_TRUST_STORE")?,
            tpm_executable: required_path("RUMAHL_TPM2_EXECUTABLE")?,
            secret_key_id,
            secret_key_object: Tpm2Object::parse(&required("RUMAHL_SECRET_KEY_OBJECT")?)
                .map_err(|_| InstallError::InvalidEnv("RUMAHL_SECRET_KEY_OBJECT"))?,
            secret_key_policy_session,
            system_trust_store,
            native_root,
            app_host_suffix: app_host_suffix()?,
        })
    }
}

/// The runtime provider with app storage wiring: container apps get their
/// private data directory mounted, and the per-app quota is enforced before an
/// app starts.
fn runtime_provider(
    config: &InstallConfig,
    state_dir: &Path,
) -> Result<PlatformRuntimeProvider, InstallError> {
    let mut provider_config =
        UnixAppRuntimeProviderConfig::new(&config.control_socket, config.runtime_uid)
            .map_err(InstallError::provider)?;
    let data_root = crate::apps_data_root();
    if let Some(root) = data_root.as_ref() {
        provider_config = provider_config
            .with_data_root(root)
            .map_err(InstallError::provider)?;
    }
    let mut provider = PlatformRuntimeProvider::new(UnixAppRuntimeProvider::new(provider_config))
        .with_platform_state_dir(state_dir.to_path_buf());
    let keys_dir = state_dir.join("keys");
    std::fs::create_dir_all(&keys_dir).map_err(InstallError::provider)?;
    std::fs::set_permissions(&keys_dir, std::fs::Permissions::from_mode(0o700))
        .map_err(InstallError::provider)?;
    let field_key = std::sync::Arc::new(
        LocalFieldKeyProvider::open_or_create(keys_dir.join("field.key"))
            .map_err(InstallError::provider)?,
    );
    let app_settings = std::sync::Arc::new(
        SqliteAppSettings::open(state_dir.join("platform.sqlite"), field_key)
            .map_err(InstallError::provider)?,
    );
    provider = provider.with_app_settings(app_settings);
    if let Some(root) = data_root {
        // An explicit deployment override caps the machine; otherwise the
        // device policy decides, resolved live before every app start.
        match crate::apps::storage_quota_override() {
            Some(quota) => {
                provider = provider.with_storage_quota(root, quota);
            }
            None => {
                let engine = crate::policy_engine::LocalPolicyEngine::open(
                    &state_dir.join("accounts.sqlite"),
                )
                .map_err(|error| {
                    InstallError::provider(std::io::Error::other(format!(
                        "policy engine unavailable: {error}"
                    )))
                })?;
                let engine = std::sync::Arc::new(engine);
                provider = provider.with_storage_quota_resolver(
                    root,
                    std::sync::Arc::new(move || {
                        rumahl_platform_web::PolicyEngine::app_storage_quota(engine.as_ref())
                    }),
                );
            }
        }
    }
    // The channel is independent of app storage: a container without `/data`
    // simply has nowhere to receive its descriptor and stays disconnected.
    provider = provider.with_channel(std::sync::Arc::new(
        crate::channel::ChannelTokens::in_state(state_dir),
    ));
    if let Some(ports) = crate::app_ports::BrokerAppPorts::from_env() {
        provider = provider.with_endpoint_ports(std::sync::Arc::new(ports));
    }
    let memory_state_dir = state_dir.to_path_buf();
    provider = provider.with_memory_limit_resolver(std::sync::Arc::new(move |installation| {
        rumahl_platform_web::app_memory::effective_app_memory_limit(
            &memory_state_dir,
            &installation.to_string(),
        )
    }));
    Ok(provider)
}

/// Builds the runtime adapter registry for the serve path when the supervisor
/// environment is configured. Returns `None` (fail closed) otherwise, so the
/// runtime control API answers 503 instead of assuming a runtime exists.
pub fn runtime_adapters_from_env(
    channels: &std::sync::Arc<rumahl_core::RuntimeChannelRegistry>,
    state_dir: &Path,
) -> Option<std::sync::Arc<rumahl_core::RuntimeAdapterRegistry>> {
    let config = InstallConfig::from_env().ok()?;
    let provider = std::sync::Arc::new(runtime_provider(&config, state_dir).ok()?);
    let mut registry = rumahl_core::RuntimeAdapterRegistry::new();
    registry
        .register(Box::new(
            rumahl_core::ProviderRuntimeAdapter::new(
                rumahl_core::RuntimeKind::Web,
                provider.clone(),
            )
            .with_channels(std::sync::Arc::clone(channels)),
        ))
        .ok()?;
    registry
        .register(Box::new(
            rumahl_core::ProviderRuntimeAdapter::new(
                rumahl_core::RuntimeKind::Container,
                provider.clone(),
            )
            .with_channels(std::sync::Arc::clone(channels)),
        ))
        .ok()?;
    registry
        .register(Box::new(
            rumahl_core::ProviderRuntimeAdapter::new(
                rumahl_core::RuntimeKind::Upstream,
                provider.clone(),
            )
            .with_channels(std::sync::Arc::clone(channels)),
        ))
        .ok()?;
    // Native system packages are installed and published, but their process
    // lifecycle belongs to the OS service supervisor. The standard runtime
    // control API therefore stays unavailable for them instead of pretending
    // that the container supervisor can manage a host binary.
    Some(std::sync::Arc::new(registry))
}

/// Verifies and installs a package, recovering interrupted container installs.
pub fn install_package(state_dir: &Path, package_dir: &Path) -> Result<(), InstallError> {
    install_with(&InstallConfig::from_env()?, state_dir, package_dir, false).map(|_| ())
}

/// Installs a package from a staged directory and returns its public metadata.
/// Uses the environment-configured supervisor/trust/TPM settings.
pub fn install_package_dir(
    state_dir: &Path,
    package_dir: &Path,
) -> Result<InstalledPackageInfo, InstallError> {
    install_with(&InstallConfig::from_env()?, state_dir, package_dir, false)
}

/// Installs a package from a staged directory after explicit user consent for
/// an unsigned custom app. Signed packages are still verified normally.
pub fn install_package_dir_consented(
    state_dir: &Path,
    package_dir: &Path,
    allow_unsigned: bool,
) -> Result<InstalledPackageInfo, InstallError> {
    install_with(
        &InstallConfig::from_env()?,
        state_dir,
        package_dir,
        allow_unsigned,
    )
}

/// Same as [`install_package_dir_consented`], reporting the real operation
/// stages (verifying package, preparing runtime, starting, finalizing).
pub fn install_package_dir_consented_with_progress(
    state_dir: &Path,
    package_dir: &Path,
    allow_unsigned: bool,
    progress: Option<rumahl_platform_web::AppProgressReporter>,
) -> Result<InstalledPackageInfo, InstallError> {
    install_with_progress(
        &InstallConfig::from_env()?,
        state_dir,
        package_dir,
        allow_unsigned,
        progress,
    )
}

/// Public metadata of an installed package, read from the trusted snapshot.
#[derive(Debug, Clone)]
pub struct InstalledPackageInfo {
    pub app_id: String,
    pub installation_id: InstallationId,
    pub title: String,
    pub version: String,
}

/// Removes an installed app and every resource recorded in its operation plan.
/// Asset files and the private data directory are removed after the durable
/// uninstall commits, so a stale directory can never keep an app discoverable.
pub fn uninstall_package_dir(
    state_dir: &Path,
    installation_id: &InstallationId,
) -> Result<InstalledPackageInfo, InstallError> {
    uninstall_with(&InstallConfig::from_env()?, state_dir, installation_id)
}

fn uninstall_with(
    config: &InstallConfig,
    state_dir: &Path,
    installation_id: &InstallationId,
) -> Result<InstalledPackageInfo, InstallError> {
    let platform = state_dir.join("platform.sqlite");
    let origin = InstallationHostOriginResolver::new(config.app_host_suffix.clone())
        .map_err(InstallError::provider)?;
    let journal = SqliteAppOperationRepository::open(&platform).map_err(InstallError::provider)?;
    let databases = SqliteAppDatabaseProvider::open(state_dir.join("databases"))
        .map_err(InstallError::provider)?;
    let oidc_repository =
        SqliteOidcClientRepository::open(&platform).map_err(InstallError::provider)?;
    let runtime_provider = runtime_provider(config, state_dir)?;
    let secret_delivery = UnixRuntimeSecretDelivery::new(
        UnixRuntimeSecretDeliveryConfig::new(&config.secret_socket, config.runtime_uid)
            .map_err(InstallError::provider)?,
    );
    let key_provider = secret_key_provider(config)?;
    let secret_store =
        SqliteSecretStore::open(&platform, key_provider).map_err(InstallError::provider)?;
    let snapshot_repository =
        SqliteSnapshotRepository::open(&platform).map_err(InstallError::provider)?;

    let mut state = PlatformState::new();
    let mut grants = InMemoryGrantStore::new();
    if let Some(snapshot) = snapshot_repository.load().map_err(InstallError::provider)? {
        PlatformRecovery::new()
            .recover(&snapshot, &mut state, &mut grants)
            .map_err(|error| InstallError::Recovery(Box::new(error)))?;
    }
    let app = state
        .installed_apps()
        .get_by_installation_id(installation_id)
        .cloned()
        .ok_or_else(|| InstallError::provider(std::io::Error::other("installation not found")))?;
    let info = InstalledPackageInfo {
        app_id: app.identity().app_id().as_str().to_owned(),
        installation_id: *installation_id,
        title: app.manifest().display_name().to_owned(),
        version: app.manifest().version().to_string(),
    };

    runtime_provider.restore_native(&state);

    let runner = AppOperationRunner::new(
        journal,
        databases,
        AppRuntimeServices::new(runtime_provider, secret_delivery),
        oidc_repository,
        origin,
        snapshot_repository,
        secret_store,
    );
    runner
        .uninstall(installation_id, &mut state, &mut grants)
        .map_err(InstallError::provider)?;

    // These directories are outside the operation journal. The snapshot and
    // grants have already committed, so cleanup is best effort and cannot
    // resurrect the app.
    let assets = state_dir
        .join("app-assets")
        .join(installation_id.to_string());
    let _ = std::fs::remove_dir_all(assets);
    if let Some(native_root) = &config.native_root {
        let _ = std::fs::remove_dir_all(native_root.join(installation_id.to_string()));
    }
    crate::app_runtime::remove_runtime_record(state_dir, installation_id);
    remove_app_data(&info.app_id);
    Ok(info)
}

/// Removes an app's data directory with the root host broker when available
/// (container-created files may be owned by arbitrary image UIDs). The local
/// fallback covers development and custom roots.
fn remove_app_data(app_id: &str) {
    if matches!(rumahl_platform_web::app_data_remove(app_id), Some(Ok(()))) {
        return;
    }
    if let Some(apps_root) = crate::apps_data_root() {
        let directory = apps_root.join(app_id);
        if let Ok(metadata) = std::fs::symlink_metadata(&directory)
            && metadata.is_dir()
            && !metadata.file_type().is_symlink()
            && directory.starts_with(&apps_root)
        {
            let _ = std::fs::remove_dir_all(&directory);
        }
    }
}

/// Reads the signed package identity for best-effort cleanup. The value is
/// only used as a single safe directory name under the apps root.
fn package_app_id(package_dir: &Path) -> Option<String> {
    let bytes = std::fs::read(package_dir.join("package.json")).ok()?;
    if bytes.len() > 512 * 1024 {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let app_id = value.get("app")?.get("appId")?.as_str()?;
    if app_id.is_empty()
        || app_id.len() > 128
        || !app_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
    {
        return None;
    }
    Some(app_id.to_owned())
}

fn install_with(
    config: &InstallConfig,
    state_dir: &Path,
    package_dir: &Path,
    allow_unsigned: bool,
) -> Result<InstalledPackageInfo, InstallError> {
    install_with_progress(config, state_dir, package_dir, allow_unsigned, None)
}

fn install_with_progress(
    config: &InstallConfig,
    state_dir: &Path,
    package_dir: &Path,
    allow_unsigned: bool,
    progress: Option<rumahl_platform_web::AppProgressReporter>,
) -> Result<InstalledPackageInfo, InstallError> {
    let platform = state_dir.join("platform.sqlite");

    let origin = InstallationHostOriginResolver::new(config.app_host_suffix.clone())
        .map_err(InstallError::provider)?;
    let journal = SqliteAppOperationRepository::open(&platform).map_err(InstallError::provider)?;
    let databases = SqliteAppDatabaseProvider::open(state_dir.join("databases"))
        .map_err(InstallError::provider)?;
    let oidc_repository =
        SqliteOidcClientRepository::open(&platform).map_err(InstallError::provider)?;
    let runtime_provider = runtime_provider(config, state_dir)?;
    let secret_delivery = UnixRuntimeSecretDelivery::new(
        UnixRuntimeSecretDeliveryConfig::new(&config.secret_socket, config.runtime_uid)
            .map_err(InstallError::provider)?,
    );
    let image_importer = UnixDockerImageImporter::new(
        UnixDockerImageImporterConfig::new(&config.image_socket, config.runtime_uid)
            .map_err(InstallError::provider)?,
    );

    let key_provider = secret_key_provider(config)?;
    let secret_store =
        SqliteSecretStore::open(&platform, key_provider).map_err(InstallError::provider)?;

    let snapshot_repository =
        SqliteSnapshotRepository::open(&platform).map_err(InstallError::provider)?;
    let mut state = PlatformState::new();
    let mut grants = InMemoryGrantStore::new();
    if let Some(snapshot) = snapshot_repository.load().map_err(InstallError::provider)? {
        PlatformRecovery::new()
            .recover(&snapshot, &mut state, &mut grants)
            .map_err(|error| InstallError::Recovery(Box::new(error)))?;
    }

    runtime_provider.restore_native(&state);

    let runner = AppOperationRunner::new(
        journal,
        databases,
        AppRuntimeServices::new(runtime_provider, secret_delivery),
        oidc_repository,
        origin,
        snapshot_repository,
        secret_store,
    );
    let runner = if let Some(reporter) = progress.clone() {
        use rumahl_platform_web::{AppOperationStage as Stage, AppProgressUpdate as Update};
        let observer: AppOperationObserver = std::sync::Arc::new(move |resource| {
            let update = match resource {
                AppOperationResource::AppDatabases => {
                    Update::new(Stage::Preparing, 20).with_detail("Preparing app storage")
                }
                AppOperationResource::RuntimeInstance => {
                    Update::new(Stage::Preparing, 24).with_detail("Preparing app runtime")
                }
                AppOperationResource::OidcClient => {
                    Update::new(Stage::Preparing, 70).with_detail("Connecting app sign-in")
                }
                AppOperationResource::RuntimeActivation => {
                    Update::new(Stage::Starting, 72).with_detail("Starting app")
                }
                AppOperationResource::PlatformSnapshot => {
                    Update::new(Stage::Finalizing, 97).with_detail("Saving installation")
                }
            };
            reporter(update);
        });
        let progress_reporter = progress.clone().expect("progress is present");
        let progress_observer: rumahl_app_operations::AppOperationProgressObserver =
            std::sync::Arc::new(move |resource, percent, detail| {
                let (stage, start, span, fallback) = match resource {
                    AppOperationResource::RuntimeInstance => {
                        (Stage::Preparing, 24u16, 46u16, "Preparing app runtime")
                    }
                    AppOperationResource::RuntimeActivation => {
                        (Stage::Starting, 72u16, 24u16, "Starting app")
                    }
                    _ => return,
                };
                let mapped = (start + u16::from(percent.min(100)) * span / 100) as u8;
                let detail = if detail.trim().is_empty() {
                    fallback
                } else {
                    detail.trim()
                };
                progress_reporter(Update::new(stage, mapped).with_detail(detail));
            });
        runner.with_observer(observer).with_progress_observer(progress_observer)
    } else {
        runner
    };

    let mut package_config =
        PackageImporterConfig::new(&config.trust_store, state_dir.join("app-assets"))
            .map_err(InstallError::Importer)?
            .with_allow_unsigned(allow_unsigned);
    if let Some(path) = &config.system_trust_store {
        package_config = package_config.with_system_trust_store(path);
    }
    if let Some(path) = &config.native_root {
        package_config = package_config
            .with_native_root(path)
            .map_err(InstallError::Importer)?;
    }
    // Upstream apps live beside the stream supervisor's persistent state so the
    // supervisor can mount the same rootfs when it starts the session.
    let upstream_root = env::var_os("RUMAHL_STREAM_STATE_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| state_dir.join("streaming-state"));
    let upstream_helper = env::var_os("RUMAHL_UPSTREAM_INSTALLER")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/local/libexec/rumahl/upstream-rootfs.sh"));
    package_config = package_config.with_upstream_root(upstream_root, upstream_helper);
    let importer =
        PackageImporter::new(package_config, image_importer).map_err(InstallError::Importer)?;

    // The publisher allowlist is a device policy; an empty list keeps every
    // trusted publisher installable.
    let allowed_engine = crate::policy_engine::LocalPolicyEngine::open(
        &state_dir.join("accounts.sqlite"),
    )
    .map_err(|error| {
        InstallError::provider(std::io::Error::other(format!(
            "policy engine unavailable: {error}"
        )))
    })?;
    let allowed_publishers = rumahl_platform_web::PolicyEngine::allowed_publishers(&allowed_engine);
    if let Some(reporter) = &progress {
        reporter(
            rumahl_platform_web::AppProgressUpdate::new(
                rumahl_platform_web::AppOperationStage::Verifying,
                12,
            )
            .with_detail("Checking app package"),
        );
    }
    // Remember a first-time install's app id before importing, so a failed
    // activation can remove the data directory the runtime created under
    // /apps. Updates keep the existing directory.
    let cleanup_app_id = package_app_id(package_dir).filter(|app_id| {
        !state
            .installed_apps()
            .apps()
            .iter()
            .any(|app| app.identity().app_id().as_str() == app_id)
    });
    // A fresh install must not inherit a stale directory left behind by an
    // older failed attempt (for example a persisted app config). Updates keep
    // their existing data.
    if let Some(app_id) = cleanup_app_id.as_deref() {
        remove_app_data(app_id);
    }
    let installed = match importer.install(
        &runner,
        package_dir,
        &mut state,
        &mut grants,
        &allowed_publishers,
    ) {
        Ok(installed) => installed,
        Err(error) => {
            if let Some(app_id) = cleanup_app_id.as_deref() {
                let still_installed = state
                    .installed_apps()
                    .apps()
                    .iter()
                    .any(|app| app.identity().app_id().as_str() == app_id);
                if !still_installed {
                    remove_app_data(app_id);
                }
            }
            return Err(InstallError::Import(error));
        }
    };

    // Public metadata of the freshly installed app, read from the trusted snapshot.
    let info = installed_info(&platform, installed.installation_id())?;

    // Record what the supervisor captured about the staged image, so the
    // extended configuration view can report it. Container packages only;
    // a failed record write means a broken state directory and surfaces.
    crate::app_runtime::write_runtime_record(
        state_dir,
        installed.installation_id(),
        installed.published(),
    )?;

    // Give the app its own directory under the apps volume, owner-only.
    if let Some(apps_root) = crate::apps_data_root() {
        let directory = apps_root.join(&info.app_id);
        std::fs::create_dir_all(&directory)?;
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o750))?;
    }

    // Access is granted, not an install side effect: every existing account gets
    // an explicit launch grant (so the app appears in the catalog) and an
    // unconditional grant per provided capability (so the capability can be
    // invoked; the providing app still enforces its own resource rules).
    if let Some(snapshot) = SqliteSnapshotRepository::open(&platform)
        .map_err(InstallError::provider)?
        .load()
        .map_err(InstallError::provider)?
    {
        let accounts = SqliteAccountStateRepository::open(state_dir.join("accounts.sqlite"))
            .map_err(InstallError::provider)?
            .load()
            .map_err(InstallError::provider)?;
        let mut recovered = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();
        PlatformRecovery::new()
            .recover(&snapshot, &mut recovered, &mut grants)
            .map_err(|error| InstallError::Recovery(Box::new(error)))?;

        let launch_permission = PermissionId::parse(crate::apps::APP_LAUNCH_PERMISSION)
            .map_err(InstallError::provider)?;
        let launch_resource = crate::apps::app_launch_resource(*installed.installation_id());
        let mut targets: Vec<(PermissionId, PermissionScope, Vec<ResourceRef>)> = vec![(
            launch_permission,
            PermissionScope::Explicit,
            vec![launch_resource],
        )];

        if let Some(app) = recovered
            .installed_apps()
            .apps()
            .iter()
            .find(|app| app.installation_id() == installed.installation_id())
        {
            for capability in app.manifest().provided_capabilities() {
                if let Ok(permission) = PermissionId::parse(capability.as_str()) {
                    targets.push((permission, PermissionScope::System, Vec::new()));
                }
            }
        }

        let mut policy = GrantIssuerPolicy::new();
        for account in accounts.accounts().accounts() {
            policy.set_user_role(*account.user_id(), UserRole::Owner);
        }
        let mut granted = false;
        for account in accounts.accounts().accounts() {
            let issuer: Identity = UserIdentity::new(*account.user_id()).into();
            let subject: Identity = UserIdentity::new(*account.user_id()).into();
            for (permission, scope, resources) in &targets {
                // An update reuses the installation's grants: only missing
                // ones are issued, so repeated imports cannot pile duplicates.
                let exists = grants.grants().iter().any(|grant| {
                    grant.subject() == &subject
                        && grant.permission() == permission
                        && grant.scope() == *scope
                        && grant.resources() == resources.as_slice()
                });
                if exists {
                    continue;
                }
                let grant = GrantAuthority::new()
                    .issue(
                        &policy,
                        issuer.clone(),
                        subject.clone(),
                        permission.clone(),
                        *scope,
                        resources.clone(),
                    )
                    .map_err(InstallError::provider)?;
                grants.insert(grant);
                granted = true;
            }
        }
        if granted {
            SqliteSnapshotRepository::open(&platform)
                .map_err(InstallError::provider)?
                .store(&PlatformSnapshot::capture(&recovered, &grants))
                .map_err(InstallError::provider)?;
        }
    }

    println!(
        "Installed or updated {} ({:?}).",
        installed.installation_id(),
        installed.published()
    );
    Ok(info)
}

fn compare_app_versions(left: &AppVersion, right: &AppVersion) -> std::cmp::Ordering {
    (left.major(), left.minor(), left.patch()).cmp(&(right.major(), right.minor(), right.patch()))
}

fn provider_version_matches(service: &rumahl_core::ContainerService, version: &AppVersion) -> bool {
    if let Some(fixed) = service.fixed_version() {
        version == fixed
    } else if let Some(minimum) = service.min_version() {
        compare_app_versions(version, minimum) != std::cmp::Ordering::Less
    } else {
        true
    }
}

/// Reads the public metadata of an installed app from the trusted snapshot.
fn installed_info(
    platform: &Path,
    installation: &InstallationId,
) -> Result<InstalledPackageInfo, InstallError> {
    let snapshot = SqliteSnapshotRepository::open(platform)
        .map_err(InstallError::provider)?
        .load()
        .map_err(InstallError::provider)?;
    let app = snapshot
        .as_ref()
        .and_then(|snapshot| {
            snapshot
                .installed_apps()
                .iter()
                .find(|app| app.installation_id() == installation)
        })
        .ok_or_else(|| {
            InstallError::provider(std::io::Error::other("installed app missing from snapshot"))
        })?;
    Ok(InstalledPackageInfo {
        app_id: app.identity().app_id().as_str().to_owned(),
        installation_id: *installation,
        title: app.manifest().display_name().to_owned(),
        version: app.manifest().version().to_string(),
    })
}

fn secret_key_provider(config: &InstallConfig) -> Result<Tpm2UnsealKeyProvider, InstallError> {
    let authorization = match &config.secret_key_policy_session {
        Some(path) => Tpm2Authorization::PolicySession(path.clone()),
        None => Tpm2Authorization::Passwordless,
    };
    let sealed_key = Tpm2SealedKey::new(
        config.secret_key_id.clone(),
        config.secret_key_object.clone(),
        authorization,
    )
    .map_err(InstallError::provider)?;
    Tpm2UnsealKeyProvider::new(
        &config.tpm_executable,
        config.secret_key_id.clone(),
        [sealed_key],
    )
    .map_err(InstallError::provider)
}

fn app_host_suffix() -> Result<String, InstallError> {
    if let Ok(suffix) = env::var("RUMAHL_APP_HOST_SUFFIX") {
        return Ok(suffix);
    }
    let origin = required("RUMAHL_PUBLIC_ORIGIN")?;
    let host = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
        .ok_or(InstallError::InvalidEnv("RUMAHL_PUBLIC_ORIGIN"))?;
    let host = host.split('/').next().unwrap_or(host);
    let host = host.split(':').next().unwrap_or(host);
    Ok(format!("apps.{host}"))
}

fn required(name: &'static str) -> Result<String, InstallError> {
    env::var(name).map_err(|_| InstallError::MissingEnv(name))
}

fn required_path(name: &'static str) -> Result<PathBuf, InstallError> {
    Ok(PathBuf::from(required(name)?))
}

fn required_u32(name: &'static str) -> Result<u32, InstallError> {
    required(name)?
        .parse()
        .map_err(|_| InstallError::InvalidEnv(name))
}

fn valid_host_suffix(suffix: &str) -> bool {
    if suffix.is_empty() || suffix.len() > 253 || suffix.contains("..") {
        return false;
    }
    suffix.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
            && label
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            && label
                .as_bytes()
                .last()
                .is_some_and(u8::is_ascii_alphanumeric)
    })
}

impl fmt::Display for InstallationHostOriginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSuffix => write!(f, "app host suffix is not a valid host name"),
        }
    }
}

impl Error for InstallationHostOriginError {}

impl From<io::Error> for InstallError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingEnv(name) => write!(f, "required environment variable {name} is missing"),
            Self::InvalidEnv(name) => {
                write!(f, "environment variable {name} has an invalid value")
            }
            Self::Io(error) => write!(f, "package installation I/O failed: {error}"),
            Self::Provider(_) => write!(f, "package installation provider setup failed"),
            Self::Importer(error) => write!(f, "package importer setup failed: {error}"),
            Self::Import(error) => write!(f, "package installation failed: {error}"),
            Self::Recovery(_) => write!(f, "platform snapshot recovery failed"),
        }
    }
}

impl Error for InstallError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Provider(error) => Some(error.as_ref()),
            Self::Importer(error) => Some(error),
            Self::Import(error) => Some(error),
            Self::Recovery(error) => Some(error.as_ref()),
            Self::MissingEnv(_) | Self::InvalidEnv(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::MetadataExt;
    use std::sync::{Arc, Mutex};
    use std::thread;

    use rumahl_app_packages::{GeneratedKey, PackageManifest, trust_store_json};
    use rumahl_core::{
        AppId, AppManifest, AppManifestValidator, AppVersion, InstalledApp, PackagePath,
        PublisherId, RuntimeDescriptor, RuntimeEndpointId, RuntimeEntrypoint, RuntimeEntrypointId,
    };
    use rumahl_platform_buildroot::{
        DockerImageReference, DockerImageTarget, RuntimeControlTarget, RuntimeControlTargetOutcome,
        RuntimeInstallationSpec, StagedDockerImageWriter, StagedImage, StagedImageEnvironment,
        UnixDockerImageServer, UnixDockerImageServerConfig, UnixRuntimeControlServer,
        UnixRuntimeControlServerConfig,
    };
    use serde_json::json;

    use super::*;

    fn installed_app() -> InstalledApp {
        let mut runtime = RuntimeDescriptor::web();
        runtime
            .add_entrypoint(RuntimeEntrypoint::web_asset(
                RuntimeEntrypointId::parse("main").unwrap(),
                PackagePath::parse("frontend/index.html").unwrap(),
            ))
            .unwrap();
        let manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            runtime,
        )
        .unwrap();
        InstalledApp::create(manifest, &AppManifestValidator::new()).unwrap()
    }

    fn container_app() -> InstalledApp {
        let mut runtime = RuntimeDescriptor::container();
        runtime
            .add_entrypoint(RuntimeEntrypoint::container_artifact(
                RuntimeEntrypointId::parse("service").unwrap(),
                PackagePath::parse("runtime/server.oci").unwrap(),
            ))
            .unwrap();
        runtime
            .add_entrypoint(RuntimeEntrypoint::endpoint(
                RuntimeEntrypointId::parse("main").unwrap(),
                RuntimeEndpointId::parse("web").unwrap(),
            ))
            .unwrap();
        let manifest = AppManifest::new(
            AppId::parse("com.rumahl.cloud").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Cloud",
            runtime,
        )
        .unwrap();
        InstalledApp::create(manifest, &AppManifestValidator::new()).unwrap()
    }

    fn runtime_provider() -> PlatformRuntimeProvider {
        let config = UnixAppRuntimeProviderConfig::new("/run/rumahl/control.sock", 0).unwrap();
        PlatformRuntimeProvider::new(UnixAppRuntimeProvider::new(config))
    }

    #[test]
    fn static_web_apps_need_no_supervisor_runtime() {
        let provider = runtime_provider();
        let app = installed_app();

        provider.prepare_installation(&app).unwrap();
        provider.activate_installation(&app).unwrap();
    }

    #[test]
    fn container_apps_are_delegated_to_the_supervisor() {
        let provider = runtime_provider();
        let app = container_app();

        assert!(matches!(
            provider.prepare_installation(&app),
            Err(PlatformRuntimeError::Supervisor(_))
        ));
    }

    #[test]
    fn prepares_the_data_directory_and_channel_material_before_start() {
        use rumahl_platform_web::ChannelAuthenticator;
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().unwrap();
        let apps = temp.path().join("apps");
        let state = temp.path().join("state");
        std::fs::create_dir(&apps).unwrap();
        std::fs::create_dir(&state).unwrap();
        let provider = PlatformRuntimeProvider::new(UnixAppRuntimeProvider::new(
            UnixAppRuntimeProviderConfig::new("/run/rumahl/control.sock", 0).unwrap(),
        ))
        .with_storage_quota(apps.clone(), u64::MAX)
        .with_channel(std::sync::Arc::new(
            crate::channel::ChannelTokens::in_state(&state),
        ));
        let app = container_app();
        let app_id = app.identity().app_id().as_str().to_owned();
        let installation = *app.identity().installation_id();

        provider.prepare_app_storage(&app).unwrap();

        let directory = apps.join(&app_id);
        assert_eq!(
            std::fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
            0o750
        );
        let material = std::fs::read_to_string(directory.join(".rumahl/channel.json")).unwrap();
        let value: serde_json::Value = serde_json::from_str(&material).unwrap();
        assert_eq!(value["protocol"], crate::channel::CHANNEL_PROTOCOL);
        assert_eq!(value["installationId"], installation.to_string());
        assert_eq!(value["socket"], crate::channel::CONTAINER_SOCKET);
        // The same token the listener will accept, and it is never world-readable.
        let auth = crate::channel::ChannelTokens::in_state(&state);
        assert_eq!(
            auth.authenticate(&installation.to_string(), value["token"].as_str().unwrap()),
            Some(installation)
        );
        assert_eq!(
            std::fs::metadata(directory.join(".rumahl/channel.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        // A repeated prepare reuses the token instead of rotating it under a
        // running app.
        provider.prepare_app_storage(&app).unwrap();
        let again: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(directory.join(".rumahl/channel.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(again["token"], value["token"]);
    }

    #[test]
    fn validates_host_suffixes() {
        assert!(InstallationHostOriginResolver::new("apps.rumahl.home.arpa").is_ok());
        assert!(matches!(
            InstallationHostOriginResolver::new(""),
            Err(InstallationHostOriginError::InvalidSuffix)
        ));
        assert!(matches!(
            InstallationHostOriginResolver::new("apps..rumahl"),
            Err(InstallationHostOriginError::InvalidSuffix)
        ));
        assert!(matches!(
            InstallationHostOriginResolver::new("-apps.rumahl"),
            Err(InstallationHostOriginError::InvalidSuffix)
        ));
        assert!(matches!(
            InstallationHostOriginResolver::new("apps.rumahl:8443"),
            Err(InstallationHostOriginError::InvalidSuffix)
        ));
    }

    #[test]
    fn resolves_installation_origin() {
        let resolver = InstallationHostOriginResolver::new("apps.rumahl.test").unwrap();
        let app = installed_app();
        let origin = resolver
            .resolve_origin(&app, &RuntimeEntrypointId::parse("main").unwrap())
            .unwrap();

        assert_eq!(
            origin,
            format!("https://{}.apps.rumahl.test", app.installation_id())
        );
    }

    #[test]
    fn refuses_to_start_an_app_whose_data_is_over_quota() {
        let storage = tempfile::tempdir().unwrap();
        let app = container_app();
        let data = storage.path().join(app.identity().app_id().as_str());
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("big.bin"), vec![0_u8; 64]).unwrap();
        let config = UnixAppRuntimeProviderConfig::new("/run/rumahl/control.sock", 0).unwrap();
        let provider = PlatformRuntimeProvider::new(UnixAppRuntimeProvider::new(config))
            .with_storage_quota(storage.path().to_path_buf(), 16);

        let error = provider.prepare_installation(&app).unwrap_err();

        assert!(matches!(error, PlatformRuntimeError::QuotaExceeded));
        // Web apps own no container storage and are never blocked by it.
        let web = PlatformRuntimeProvider::new(UnixAppRuntimeProvider::new(
            UnixAppRuntimeProviderConfig::new("/run/rumahl/control.sock", 0).unwrap(),
        ))
        .with_storage_quota(storage.path().to_path_buf(), 16);
        assert!(web.prepare_installation(&installed_app()).is_ok());
    }

    #[test]
    fn dynamic_policy_quota_grows_beyond_a_small_configured_value() {
        let storage = tempfile::tempdir().unwrap();
        let app = container_app();
        let data = storage.path().join(app.identity().app_id().as_str());
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("big.bin"), vec![0_u8; 64]).unwrap();
        let config = UnixAppRuntimeProviderConfig::new("/run/rumahl/control.sock", 0).unwrap();
        // A policy value far below the app's used bytes is only a floor; the
        // live filesystem budget grows, so the app is not blocked by a limit
        // the user forgot about. It proceeds to the supervisor (and fails
        // there only because the test has no supervisor socket).
        let provider = PlatformRuntimeProvider::new(UnixAppRuntimeProvider::new(config))
            .with_storage_quota_resolver(
                storage.path().to_path_buf(),
                std::sync::Arc::new(|| 16),
            );
        let error = provider.prepare_installation(&app).unwrap_err();
        assert!(matches!(error, PlatformRuntimeError::Supervisor(_)));
    }

    #[test]
    fn refuses_to_start_when_storage_usage_cannot_be_measured() {
        let storage = tempfile::tempdir().unwrap();
        let app = container_app();
        let mut path = storage.path().join(app.identity().app_id().as_str());
        std::fs::create_dir(&path).unwrap();
        for _ in 0..66 {
            path = path.join("nested");
            std::fs::create_dir(&path).unwrap();
        }
        std::fs::write(path.join("hidden.bin"), vec![0_u8; 64]).unwrap();
        let config = UnixAppRuntimeProviderConfig::new("/run/rumahl/control.sock", 0).unwrap();
        let provider = PlatformRuntimeProvider::new(UnixAppRuntimeProvider::new(config))
            .with_storage_quota(storage.path().to_path_buf(), 1024);
        assert!(matches!(
            provider.prepare_installation(&app),
            Err(PlatformRuntimeError::StorageUnavailable)
        ));

        // A failed policy lookup resolves to zero and also blocks a fresh app.
        let empty = tempfile::tempdir().unwrap();
        let blocked = PlatformRuntimeProvider::new(UnixAppRuntimeProvider::new(
            UnixAppRuntimeProviderConfig::new("/run/rumahl/control.sock", 0).unwrap(),
        ))
        .with_storage_quota(empty.path().to_path_buf(), 0);
        assert!(matches!(
            blocked.prepare_installation(&app),
            Err(PlatformRuntimeError::QuotaExceeded)
        ));
    }

    #[test]
    fn installs_a_signed_web_package_end_to_end() {
        let state = tempfile::tempdir().unwrap();
        let package = tempfile::tempdir().unwrap();

        // A key pair plus the trust store that authorizes it.
        let generated = GeneratedKey::generate("publisher-1").unwrap();
        let trust_store_path = state.path().join("trust-store.json");
        fs::write(
            &trust_store_path,
            serde_json::to_vec(&trust_store_json(
                "publisher-1",
                "com.rumahl",
                &generated.public_key(),
            ))
            .unwrap(),
        )
        .unwrap();

        // Payload and the signed manifest.
        fs::create_dir_all(package.path().join("frontend")).unwrap();
        fs::write(
            package.path().join("frontend/index.html"),
            b"<html>notes</html>",
        )
        .unwrap();
        let template = json!({
            "formatVersion": 1,
            "publisherId": "com.rumahl",
            "app": {
                "appId": "com.rumahl.notes",
                "version": "1.0.0",
                "displayName": "Notes",
                "runtime": {
                    "kind": "web",
                    "entrypoints": [
                        { "id": "main", "kind": "web-asset", "path": "frontend/index.html" },
                    ],
                },
            },
        });
        let manifest =
            PackageManifest::from_bytes(&serde_json::to_vec(&template).unwrap()).unwrap();
        generated
            .key_store()
            .signer()
            .unwrap()
            .sign(package.path(), &manifest)
            .unwrap();

        let config = InstallConfig {
            runtime_uid: 0,
            control_socket: state.path().join("control.sock"),
            secret_socket: state.path().join("secret.sock"),
            image_socket: state.path().join("image.sock"),
            trust_store: trust_store_path,
            tpm_executable: PathBuf::from("/usr/bin/tpm2_unseal"),
            secret_key_id: SecretEncryptionKeyId::parse("root-1").unwrap(),
            secret_key_object: state.path().join("root-1.ctx").into(),
            secret_key_policy_session: None,
            system_trust_store: None,
            native_root: None,
            app_host_suffix: "apps.rumahl.test".to_owned(),
        };

        install_with(&config, state.path(), package.path(), false).unwrap();

        // The snapshot records the app and its assets are published.
        let snapshot = SqliteSnapshotRepository::open(state.path().join("platform.sqlite"))
            .unwrap()
            .load()
            .unwrap()
            .unwrap();
        assert_eq!(snapshot.installed_apps().len(), 1);

        let installation = fs::read_dir(state.path().join("app-assets"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.is_dir())
            .unwrap();
        assert_eq!(
            fs::read(installation.join("frontend/index.html")).unwrap(),
            b"<html>notes</html>"
        );
    }

    #[test]
    fn installs_an_unsigned_web_package_only_with_explicit_consent() {
        let state = tempfile::tempdir().unwrap();
        let package = tempfile::tempdir().unwrap();
        let generated = GeneratedKey::generate("publisher-1").unwrap();
        let trust_store_path = state.path().join("trust-store.json");
        fs::write(
            &trust_store_path,
            serde_json::to_vec(&trust_store_json(
                "publisher-1",
                "com.rumahl",
                &generated.public_key(),
            ))
            .unwrap(),
        )
        .unwrap();
        fs::create_dir_all(package.path().join("frontend")).unwrap();
        fs::write(
            package.path().join("frontend/index.html"),
            b"<html>custom</html>",
        )
        .unwrap();
        let template = json!({
            "formatVersion": 1,
            "publisherId": "com.rumahl",
            "app": {
                "appId": "com.rumahl.custom",
                "version": "1.0.0",
                "displayName": "Custom",
                "runtime": {
                    "kind": "web",
                    "entrypoints": [
                        { "id": "main", "kind": "web-asset", "path": "frontend/index.html" },
                    ],
                },
            },
        });
        let manifest =
            PackageManifest::from_bytes(&serde_json::to_vec(&template).unwrap()).unwrap();
        generated
            .key_store()
            .signer()
            .unwrap()
            .sign(package.path(), &manifest)
            .unwrap();
        fs::remove_file(package.path().join("package.sig.json")).unwrap();

        let config = InstallConfig {
            runtime_uid: 0,
            control_socket: state.path().join("control.sock"),
            secret_socket: state.path().join("secret.sock"),
            image_socket: state.path().join("image.sock"),
            trust_store: trust_store_path,
            tpm_executable: PathBuf::from("/usr/bin/tpm2_unseal"),
            secret_key_id: SecretEncryptionKeyId::parse("root-1").unwrap(),
            secret_key_object: state.path().join("root-1.ctx").into(),
            secret_key_policy_session: None,
            system_trust_store: None,
            native_root: None,
            app_host_suffix: "apps.rumahl.test".to_owned(),
        };

        assert!(install_with(&config, state.path(), package.path(), false).is_err());
        install_with(&config, state.path(), package.path(), true).unwrap();

        let snapshot = SqliteSnapshotRepository::open(state.path().join("platform.sqlite"))
            .unwrap()
            .load()
            .unwrap()
            .unwrap();
        assert_eq!(snapshot.installed_apps().len(), 1);
        assert_eq!(
            snapshot.installed_apps()[0].manifest().display_name(),
            "Custom"
        );
    }

    #[test]
    fn installation_grants_launch_and_capabilities_to_existing_accounts() {
        let state = tempfile::tempdir().unwrap();
        let package = tempfile::tempdir().unwrap();

        let generated = GeneratedKey::generate("publisher-1").unwrap();
        let trust_store_path = state.path().join("trust-store.json");
        fs::write(
            &trust_store_path,
            serde_json::to_vec(&trust_store_json(
                "publisher-1",
                "com.rumahl",
                &generated.public_key(),
            ))
            .unwrap(),
        )
        .unwrap();
        fs::create_dir_all(package.path().join("frontend")).unwrap();
        fs::write(
            package.path().join("frontend/index.html"),
            b"<html>notes</html>",
        )
        .unwrap();
        let template = json!({
            "formatVersion": 1,
            "publisherId": "com.rumahl",
            "app": {
                "appId": "com.rumahl.notes",
                "version": "1.0.0",
                "displayName": "Notes",
                "runtime": {
                    "kind": "web",
                    "entrypoints": [
                        { "id": "main", "kind": "web-asset", "path": "frontend/index.html" },
                    ],
                },
                "providedCapabilities": ["rumahl.files.preview"],
            },
        });
        let manifest =
            PackageManifest::from_bytes(&serde_json::to_vec(&template).unwrap()).unwrap();
        generated
            .key_store()
            .signer()
            .unwrap()
            .sign(package.path(), &manifest)
            .unwrap();

        let password = rumahl_account_auth::SessionToken::generate()
            .unwrap()
            .encode()
            .to_string();
        crate::provision(
            &state.path().join("accounts.sqlite"),
            "developer",
            "Developer",
            password,
            crate::LocalPasswordBlocklist::default(),
        )
        .unwrap();

        let config = InstallConfig {
            runtime_uid: 0,
            control_socket: state.path().join("control.sock"),
            secret_socket: state.path().join("secret.sock"),
            image_socket: state.path().join("image.sock"),
            trust_store: trust_store_path,
            tpm_executable: PathBuf::from("/usr/bin/tpm2_unseal"),
            secret_key_id: SecretEncryptionKeyId::parse("root-1").unwrap(),
            secret_key_object: state.path().join("root-1.ctx").into(),
            secret_key_policy_session: None,
            system_trust_store: None,
            native_root: None,
            app_host_suffix: "apps.rumahl.test".to_owned(),
        };
        install_with(&config, state.path(), package.path(), false).unwrap();

        let snapshot = SqliteSnapshotRepository::open(state.path().join("platform.sqlite"))
            .unwrap()
            .load()
            .unwrap()
            .unwrap();
        let accounts = SqliteAccountStateRepository::open(state.path().join("accounts.sqlite"))
            .unwrap()
            .load()
            .unwrap();
        let user = *accounts.accounts().accounts()[0].user_id();
        let identity = rumahl_platform_web::ShellIdentity {
            user_id: user,
            session_id: rumahl_core::SessionId::new(),
        };
        let authorized = crate::apps::authorized_apps(&snapshot, identity).unwrap();
        assert_eq!(authorized.len(), 1);
        assert_eq!(
            authorized[0].identity().app_id().as_str(),
            "com.rumahl.notes"
        );

        // The provided capability is granted unconditionally to the account.
        let capability = PermissionId::parse("rumahl.files.preview").unwrap();
        assert!(snapshot.grants().iter().any(|grant| {
            grant.permission() == &capability && grant.scope() == PermissionScope::System
        }));
    }

    /// Fake supervisor runtime target: preparation fails until the image
    /// reference has been staged, mirroring the Docker resolver's fail-closed
    /// behaviour.
    #[derive(Clone)]
    struct FakeRuntimeTarget {
        image_root: PathBuf,
    }

    impl RuntimeControlTarget for FakeRuntimeTarget {
        type Error = std::io::Error;

        fn prepare(
            &self,
            spec: RuntimeInstallationSpec,
        ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
            let installation = spec.identity().installation_id();
            let staged = self
                .image_root
                .join(installation.to_string())
                .join("image-reference")
                .is_file();
            Ok(if staged {
                RuntimeControlTargetOutcome::Accepted {
                    state: AppRuntimeInstallationState::Prepared,
                    changed: true,
                }
            } else {
                RuntimeControlTargetOutcome::Rejected
            })
        }

        fn activate(
            &self,
            _spec: RuntimeInstallationSpec,
        ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
            Ok(RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Active,
                changed: true,
            })
        }

        fn installation_state(
            &self,
            _installation_id: rumahl_core::InstallationId,
        ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
            Ok(RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Active,
                changed: false,
            })
        }

        fn deactivate(
            &self,
            _installation_id: rumahl_core::InstallationId,
        ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
            Ok(RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Prepared,
                changed: false,
            })
        }

        fn remove(
            &self,
            _installation_id: rumahl_core::InstallationId,
        ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
            Ok(RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Absent,
                changed: false,
            })
        }
    }

    /// Fake supervisor image target: records the archive and publishes the RDI1
    /// reference the runtime target checks.
    #[derive(Clone)]
    struct FakeImageTarget {
        image_root: PathBuf,
        imported: Arc<Mutex<Vec<(String, String)>>>,
    }

    impl DockerImageTarget for FakeImageTarget {
        type Error = std::io::Error;

        fn import_archive(
            &self,
            installation_id: &rumahl_core::InstallationId,
            artifact: &PackagePath,
            archive: &[u8],
        ) -> Result<StagedImage, Self::Error> {
            if archive.is_empty() {
                return Err(std::io::Error::other("empty archive"));
            }
            self.imported
                .lock()
                .unwrap()
                .push((installation_id.to_string(), artifact.as_str().to_owned()));
            let reference =
                DockerImageReference::parse(format!("sha256:{}", "a".repeat(64))).unwrap();
            StagedDockerImageWriter::new(&self.image_root)
                .unwrap()
                .write(installation_id, artifact, &reference)
                .unwrap();
            Ok(StagedImage::new(
                reference,
                vec![
                    StagedImageEnvironment::parse("PATH=/usr/bin:/bin").unwrap(),
                    StagedImageEnvironment::parse("RUMAHL_SEALED_SECRET=hidden").unwrap(),
                ],
            ))
        }
    }

    fn spawn_control_server(
        socket: &Path,
        uid: u32,
        target: FakeRuntimeTarget,
    ) -> thread::JoinHandle<()> {
        let server = UnixRuntimeControlServer::bind(
            UnixRuntimeControlServerConfig::new(socket, uid).unwrap(),
            target,
        )
        .unwrap();
        thread::spawn(move || while server.serve_once().is_ok() {})
    }

    fn spawn_image_server(
        socket: &Path,
        uid: u32,
        target: FakeImageTarget,
    ) -> thread::JoinHandle<()> {
        let server = UnixDockerImageServer::bind(
            UnixDockerImageServerConfig::new(socket, uid).unwrap(),
            target,
        )
        .unwrap();
        thread::spawn(move || while server.serve_once().is_ok() {})
    }

    #[test]
    fn installs_a_signed_container_package_end_to_end() {
        let state = tempfile::tempdir().unwrap();
        let package = tempfile::tempdir().unwrap();
        let image_root = state.path().join("images");
        fs::create_dir(&image_root).unwrap();
        let uid = fs::metadata(state.path()).unwrap().uid();

        let generated = GeneratedKey::generate("publisher-1").unwrap();
        let trust_store_path = state.path().join("trust-store.json");
        fs::write(
            &trust_store_path,
            serde_json::to_vec(&trust_store_json(
                "publisher-1",
                "com.rumahl",
                &generated.public_key(),
            ))
            .unwrap(),
        )
        .unwrap();

        fs::create_dir_all(package.path().join("runtime")).unwrap();
        fs::write(
            package.path().join("runtime/server.oci"),
            b"not-a-real-image",
        )
        .unwrap();
        let template = json!({
            "formatVersion": 1,
            "publisherId": "com.rumahl",
            "app": {
                "appId": "com.rumahl.cloud",
                "version": "1.0.0",
                "displayName": "Cloud",
                "runtime": {
                    "kind": "container",
                    "entrypoints": [
                        { "id": "service", "kind": "container-artifact", "path": "runtime/server.oci" },
                        { "id": "main", "kind": "endpoint", "endpoint": "web" },
                    ],
                },
            },
        });
        let manifest =
            PackageManifest::from_bytes(&serde_json::to_vec(&template).unwrap()).unwrap();
        generated
            .key_store()
            .signer()
            .unwrap()
            .sign(package.path(), &manifest)
            .unwrap();

        let control_socket = state.path().join("control.sock");
        let image_socket = state.path().join("image.sock");
        let imported = Arc::new(Mutex::new(Vec::new()));
        let _control = spawn_control_server(
            &control_socket,
            uid,
            FakeRuntimeTarget {
                image_root: image_root.clone(),
            },
        );
        let _images = spawn_image_server(
            &image_socket,
            uid,
            FakeImageTarget {
                image_root: image_root.clone(),
                imported: Arc::clone(&imported),
            },
        );

        let config = InstallConfig {
            runtime_uid: uid,
            control_socket,
            secret_socket: state.path().join("secret.sock"),
            image_socket,
            trust_store: trust_store_path,
            tpm_executable: PathBuf::from("/usr/bin/tpm2_unseal"),
            secret_key_id: SecretEncryptionKeyId::parse("root-1").unwrap(),
            secret_key_object: state.path().join("root-1.ctx").into(),
            secret_key_policy_session: None,
            system_trust_store: None,
            native_root: None,
            app_host_suffix: "apps.rumahl.test".to_owned(),
        };

        install_with(&config, state.path(), package.path(), false).unwrap();

        let snapshot = SqliteSnapshotRepository::open(state.path().join("platform.sqlite"))
            .unwrap()
            .load()
            .unwrap()
            .unwrap();
        assert_eq!(snapshot.installed_apps().len(), 1);

        // The image was imported exactly once for the installed app.
        let installation_id = snapshot.installed_apps()[0].installation_id();
        assert_eq!(
            imported.lock().unwrap().as_slice(),
            &[(installation_id.to_string(), "runtime/server.oci".to_owned())]
        );

        // The supervisor's captured image metadata is recorded next to the
        // app state, with the credential-sounding entry still stored raw —
        // the display filter runs at read time, not at capture time.
        let record = crate::app_runtime::read_runtime_record(state.path(), installation_id)
            .expect("container install records its image metadata");
        assert_eq!(record.image, format!("sha256:{}", "a".repeat(64)));
        assert_eq!(
            record.environment,
            vec![
                ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
                ("RUMAHL_SEALED_SECRET".to_owned(), "hidden".to_owned()),
            ]
        );

        // A newer package for the same app id updates the installation in
        // place: same identity, one app, and the image record follows.
        let upgrade = tempfile::tempdir().unwrap();
        fs::create_dir_all(upgrade.path().join("runtime")).unwrap();
        fs::write(
            upgrade.path().join("runtime/server.oci"),
            b"not-a-real-image",
        )
        .unwrap();
        let mut upgraded = template.clone();
        upgraded["app"]["version"] = json!("1.1.0");
        let manifest =
            PackageManifest::from_bytes(&serde_json::to_vec(&upgraded).unwrap()).unwrap();
        generated
            .key_store()
            .signer()
            .unwrap()
            .sign(upgrade.path(), &manifest)
            .unwrap();

        install_with(&config, state.path(), upgrade.path(), false).unwrap();

        let snapshot = SqliteSnapshotRepository::open(state.path().join("platform.sqlite"))
            .unwrap()
            .load()
            .unwrap()
            .unwrap();
        assert_eq!(snapshot.installed_apps().len(), 1);
        assert_eq!(
            snapshot.installed_apps()[0]
                .manifest()
                .version()
                .to_string(),
            "1.1.0"
        );
        assert_eq!(
            snapshot.installed_apps()[0].installation_id(),
            installation_id
        );
        assert_eq!(imported.lock().unwrap().len(), 2);
        assert!(
            crate::app_runtime::read_runtime_record(state.path(), installation_id).is_some(),
            "the update refreshes the recorded image metadata"
        );
    }
}
