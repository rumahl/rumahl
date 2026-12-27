//! Installation metadata and explicit launch grants come from the platform snapshot.
//! Published web roots are immutable, installation-specific directories.
use rumahl_app_operations::AppOperationRunnerError;
use rumahl_core::*;
use rumahl_persistence_sqlite::{
    SqliteAccountRoles, SqliteAccountStateRepository, SqliteSnapshotRepository,
};
use rumahl_platform_buildroot::{PackageImportError, UnixAppRuntimeProviderError};
use rumahl_platform_web::{
    AppAccessError, AppAsset, AppData, AppDataEntry, AppDependency, AppFileAccess, AppFileOutcome,
    AppGrantInfo, AppGrantState, AppOperationStage, AppProgressReporter, AppProvider,
    AppRuntimeEnvironment, AppSettingInfo, AppSettingOptionInfo, AppStorageInfo, BrowserDelivery,
    CapabilityOutcome, CapabilityResource, CapabilityResult, CatalogApp, ContainerEndpointInfo,
    GrantIssue, ImportedApp, PackageUploadFile, RuntimeState, ShellIdentity, StreamProfile,
    StreamSession,
};
use rustix::fs::{Dir, FileType, Mode, OFlags, fstat, open, openat};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const APP_LAUNCH_PERMISSION: &str = "rumahl.apps.launch";
pub fn app_launch_resource(installation: InstallationId) -> ResourceRef {
    ResourceRef::new(
        ResourceNamespace::parse("rumahl.apps").unwrap(),
        ResourceKind::parse("installation").unwrap(),
        ResourceKey::parse(installation.to_string()).unwrap(),
    )
}
/// The permission ids an installed app's manifest declares, sorted, deduped and
/// bounded. The shell gates each app <-> OS bridge method against this list.
fn app_system_capabilities(app: &InstalledAppSnapshot) -> Vec<String> {
    let mut ids: Vec<String> = app
        .manifest()
        .required_system_capabilities()
        .map(|capability| capability.as_str().to_owned())
        .collect();
    ids.sort();
    ids.dedup();
    ids.truncate(64);
    ids
}

fn app_capabilities(app: &InstalledAppSnapshot) -> Vec<String> {
    let mut ids: Vec<String> = app
        .manifest()
        .permission_requests()
        .iter()
        .map(|request| request.permission().as_str().to_owned())
        .collect();
    ids.sort();
    ids.dedup();
    ids.truncate(64);
    ids
}

pub fn authorized_apps(
    snapshot: &PlatformSnapshot,
    identity: ShellIdentity,
) -> Result<Vec<InstalledAppSnapshot>, AppAccessError> {
    let mut state = PlatformState::new();
    let mut grants = InMemoryGrantStore::new();
    PlatformRecovery::new()
        .recover(snapshot, &mut state, &mut grants)
        .map_err(|_| AppAccessError::Unavailable)?;
    let context =
        OperationContext::for_user(UserIdentity::new(identity.user_id), identity.session_id);
    let permission = PermissionId::parse(APP_LAUNCH_PERMISSION).unwrap();
    let mut result: Vec<_> = snapshot
        .installed_apps()
        .iter()
        .filter(|app| {
            let request = AuthorizationRequest::new(
                context.clone(),
                permission.clone(),
                Some(app_launch_resource(*app.installation_id())),
            );
            AuthorizationEngine::new().authorize(&request, grants.grants())
                == AuthorizationDecision::Allow
        })
        .cloned()
        .collect();
    // Keep install order stable so a newly installing app keeps its desktop
    // and launcher slot when the operation finishes (UUIDv7 is time-ordered).
    result.sort_by(|a, b| {
        a.installation_id()
            .as_uuid()
            .as_bytes()
            .cmp(b.installation_id().as_uuid().as_bytes())
    });
    if result.len() > 256 {
        return Err(AppAccessError::Unavailable);
    }
    Ok(result)
}
pub struct PersistentApps {
    pub(crate) accounts: SqliteAccountStateRepository,
    pub(crate) platform: SqliteSnapshotRepository,
    pub(crate) root: PathBuf,
    /// Apps data volume root, one directory per app id. `None` disables app-data browsing.
    data_root: Option<PathBuf>,
    /// Runtime adapters for status/start/stop. `None` fails closed.
    runtime: Option<Arc<rumahl_core::RuntimeAdapterRegistry>>,
    /// Account roles for grant issuer policies. `None` fails consent closed.
    pub(crate) roles: Option<SqliteAccountRoles>,
    /// Personal files, so consented app access can act on the user's files.
    /// `None` fails file access closed.
    pub(crate) files: Option<Arc<dyn rumahl_core::PersonalFiles>>,
    /// Session-scoped grants; memory-only by design.
    pub(crate) session_grants: crate::app_grants::SessionGrantStore,
    /// Configured per-app storage quota floor for the private data directory.
    storage_quota: u64,
    /// Live policy resolver; when set, app storage budgets grow dynamically
    /// with usable free space on the data volume.
    storage_quota_resolver: Option<Arc<dyn Fn() -> u64 + Send + Sync>>,
    /// Persisted manifest setting values; secrets are sealed at rest.
    pub(crate) settings: Option<Arc<rumahl_persistence_sqlite::SqliteAppSettings>>,
    /// Durable network-origin consents.
    pub(crate) network: Option<Arc<rumahl_persistence_sqlite::SqliteNetworkGrants>>,
    /// Session-only network consents, keyed by session and installation.
    pub(crate) network_sessions: NetworkSessions,
    /// Short-lived identities created by the local CLI after SO_PEERCRED
    /// Linux UID verification. They never appear in the session list.
    local_sessions: std::sync::Mutex<HashMap<SessionId, UserId>>,
    /// Development stream supervisor. `None` keeps stream launch fail-closed.
    streams: Option<Arc<crate::stream_supervisor::LocalStreamSupervisor>>,
}

/// Session-only network approvals: (session, installation) → [(origin, expiry, allow_private)].
pub(crate) type NetworkSessions = std::sync::Mutex<
    std::collections::HashMap<(SessionId, InstallationId), Vec<(String, Option<u64>, bool)>>,
>;

/// Default per-app storage quota: 16 GiB of private app data.
pub const DEFAULT_APP_STORAGE_QUOTA: u64 = rumahl_core::DEFAULT_APP_STORAGE_QUOTA_BYTES;

/// Reads `RUMAHL_APP_STORAGE_MIB`; an unset value keeps the default and an
/// invalid one is a configuration error, never a silent fallback.
pub fn storage_quota_from_env() -> Result<u64, std::io::Error> {
    match storage_quota_override() {
        Some(quota) => Ok(quota),
        None => Ok(DEFAULT_APP_STORAGE_QUOTA),
    }
}

/// An explicit deployment override for the per-app storage quota, in MiB.
/// Without one the device policy decides.
pub fn storage_quota_override() -> Option<u64> {
    let value = std::env::var("RUMAHL_APP_STORAGE_MIB").ok()?;
    let mib: u64 = value.trim().parse().ok()?;
    (mib > 0 && mib <= 1024 * 1024).then(|| mib * 1024 * 1024)
}
/// Bound for one usage measurement: unlimited walks would let a huge tree
/// stall a request, so the report stops and says "at least this much".
const MAX_USAGE_INODES: usize = 100_000;
const MAX_USAGE_DEPTH: usize = 64;

impl PersistentApps {
    pub fn open(
        accounts: &Path,
        platform: &Path,
        root: PathBuf,
    ) -> Result<Self, crate::ServiceError> {
        if !root.is_absolute() {
            return Err(std::io::Error::other("app assets root must be absolute").into());
        }
        Ok(Self {
            accounts: SqliteAccountStateRepository::open(accounts)?,
            platform: SqliteSnapshotRepository::open(platform)?,
            root,
            data_root: None,
            runtime: None,
            streams: None,
            roles: None,
            files: None,
            session_grants: crate::app_grants::SessionGrantStore::new(),
            storage_quota: DEFAULT_APP_STORAGE_QUOTA,
            storage_quota_resolver: None,
            settings: None,
            network: None,
            network_sessions: std::sync::Mutex::new(std::collections::HashMap::new()),
            local_sessions: std::sync::Mutex::new(HashMap::new()),
        })
    }

    /// Attaches the persisted setting values and durable network consents.
    pub fn with_app_configuration(
        mut self,
        settings: Arc<rumahl_persistence_sqlite::SqliteAppSettings>,
        network: Arc<rumahl_persistence_sqlite::SqliteNetworkGrants>,
    ) -> Self {
        self.settings = Some(settings);
        self.network = Some(network);
        self
    }

    /// Attaches the account-role store used to authorize grant issuers.
    pub fn with_account_roles(mut self, accounts: &Path) -> Result<Self, crate::ServiceError> {
        self.roles = Some(rumahl_persistence_sqlite::SqliteAccountRoles::open(
            accounts,
        )?);
        Ok(self)
    }

    /// Attaches the personal-files store so consented app file access can
    /// read and write the calling user's documents.
    pub fn with_personal_files(mut self, files: Arc<dyn rumahl_core::PersonalFiles>) -> Self {
        self.files = Some(files);
        self
    }

    /// Overrides the per-app storage quota (bytes) with a fixed value.
    pub fn with_storage_quota(mut self, quota: u64) -> Self {
        self.storage_quota = quota;
        self.storage_quota_resolver = None;
        self
    }

    /// Resolves the configured storage policy live and derives the effective
    /// per-app budget dynamically from the data volume's free space.
    pub fn with_storage_quota_resolver(
        mut self,
        resolve: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Self {
        self.storage_quota_resolver = Some(resolve);
        self
    }

    /// Enables isolated stream sessions through a configured engine supervisor.
    pub fn with_stream_supervisor(
        mut self,
        supervisor: Arc<crate::stream_supervisor::LocalStreamSupervisor>,
    ) -> Self {
        self.streams = Some(supervisor);
        self
    }

    /// Pushes a changed background permission to any live streamed session
    /// for this installation.
    pub(crate) fn set_stream_background(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        enabled: bool,
    ) {
        if let Some(streams) = &self.streams {
            streams.set_background(&identity, installation, enabled);
        }
    }

    /// Enables runtime status/start/stop through the registered adapters.
    pub fn with_runtime_adapters(
        mut self,
        runtime: Arc<rumahl_core::RuntimeAdapterRegistry>,
    ) -> Self {
        self.runtime = Some(runtime);
        self
    }

    /// Enables read-only browsing of each app's private data directory.
    pub fn with_data_root(mut self, data_root: PathBuf) -> Result<Self, crate::ServiceError> {
        if !data_root.is_absolute() {
            return Err(std::io::Error::other("app data root must be absolute").into());
        }
        self.data_root = Some(data_root);
        Ok(self)
    }
    /// Recovers platform state and builds a runtime controller when runtime
    /// adapters are configured. Fails closed otherwise.
    pub(crate) fn runtime_control(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<RuntimeController, AppAccessError> {
        let adapters = self.runtime.clone().ok_or_else(|| AppAccessError::Action {
            code: "runtime-unavailable".to_owned(),
            detail: Some("the app runtime supervisor is not configured".to_owned()),
            retryable: true,
        })?;
        self.app(identity, installation)?;
        let snapshot = self
            .platform
            .load()
            .map_err(|error| AppAccessError::Action {
                code: "platform-state-unavailable".to_owned(),
                detail: Some(error_chain_text(&error)),
                retryable: true,
            })?
            .ok_or_else(|| AppAccessError::Action {
                code: "platform-state-unavailable".to_owned(),
                detail: Some("no platform state has been recorded yet".to_owned()),
                retryable: true,
            })?;
        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();
        PlatformRecovery::new()
            .recover(&snapshot, &mut state, &mut grants)
            .map_err(|error| AppAccessError::Action {
                code: "platform-state-recovery-failed".to_owned(),
                detail: Some(error.to_string()),
                retryable: false,
            })?;
        Ok(RuntimeController::new(Arc::new(state), adapters))
    }

    fn apps(&self, identity: ShellIdentity) -> Result<Vec<InstalledAppSnapshot>, AppAccessError> {
        self.authenticate(identity)?;
        match self
            .platform
            .load()
            .map_err(|_| AppAccessError::Unavailable)?
        {
            None => Ok(vec![]),
            Some(snapshot) => authorized_apps(&snapshot, identity),
        }
    }
    /// Confirms the account can authenticate and the session is live.
    pub(crate) fn authenticate(&self, identity: ShellIdentity) -> Result<(), AppAccessError> {
        let accounts = self
            .accounts
            .load()
            .map_err(|_| AppAccessError::Unavailable)?;
        let now = UnixTimestamp::now().map_err(|_| AppAccessError::Unavailable)?;
        let local = self
            .local_sessions
            .lock()
            .ok()
            .and_then(|sessions| sessions.get(&identity.session_id).copied())
            == Some(identity.user_id);
        if accounts
            .accounts()
            .get(&identity.user_id)
            .is_some_and(|a| a.can_authenticate())
            && (local
                || accounts
                    .sessions()
                    .get(&identity.session_id)
                    .is_some_and(|s| s.user_id() == &identity.user_id && s.is_active_at(now)))
        {
            Ok(())
        } else {
            Err(AppAccessError::Denied)
        }
    }
    pub(crate) fn app(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<InstalledAppSnapshot, AppAccessError> {
        self.apps(identity)?
            .into_iter()
            .find(|app| *app.installation_id() == installation)
            .ok_or(AppAccessError::Denied)
    }
    fn surface_entry<'a>(app: &'a InstalledAppSnapshot, surface: &str) -> Option<&'a str> {
        let id = ContributionId::parse(surface).ok()?;
        let declaration = app
            .manifest()
            .surfaces()
            .iter()
            .find(|candidate| candidate.id() == &id)?;
        let entrypoint = declaration.entrypoint()?;
        let runtime = app.manifest().runtime();
        let target = runtime.entrypoint(entrypoint)?;
        if target.kind() != RuntimeEntrypointKind::WebAsset {
            return None;
        }
        target.target().package_path().map(PackagePath::as_str)
    }
    fn web_entry(app: &InstalledAppSnapshot) -> Option<&str> {
        if app.manifest().runtime().kind() != RuntimeKind::Web {
            return None;
        }
        // No implicit choice among multiple entrypoints; the public web entry is main.
        let main = RuntimeEntrypointId::parse("main").ok()?;
        app.manifest()
            .runtime()
            .entrypoint(&main)?
            .target()
            .package_path()
            .map(PackagePath::as_str)
    }
    fn read_asset(
        &self,
        installation: InstallationId,
        path: &str,
        contents: bool,
    ) -> Result<AppAsset, AppAccessError> {
        PackagePath::parse(path).map_err(|_| AppAccessError::Denied)?;
        let content_type = match Path::new(path).extension().and_then(|e| e.to_str()) {
            Some("html") => "text/html; charset=utf-8",
            Some("js" | "mjs") => "text/javascript; charset=utf-8",
            Some("css") => "text/css; charset=utf-8",
            Some("json") => "application/json",
            Some("png") => "image/png",
            Some("jpg" | "jpeg") => "image/jpeg",
            Some("svg") => "image/svg+xml",
            Some("webp") => "image/webp",
            Some("gif") => "image/gif",
            Some("ico") => "image/x-icon",
            Some("woff") => "font/woff",
            Some("woff2") => "font/woff2",
            _ => return Err(AppAccessError::Denied),
        };
        let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::DIRECTORY;
        let root = open(&self.root, flags, Mode::empty()).map_err(|_| AppAccessError::Denied)?;
        let mut directory = openat(&root, installation.to_string(), flags, Mode::empty())
            .map_err(|_| AppAccessError::Denied)?;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_some() {
                directory = openat(&directory, part, flags, Mode::empty())
                    .map_err(|_| AppAccessError::Denied)?;
            } else {
                let fd = openat(
                    &directory,
                    part,
                    OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
                    Mode::empty(),
                )
                .map_err(|_| AppAccessError::Denied)?;
                let stat = fstat(&fd).map_err(|_| AppAccessError::Denied)?;
                if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
                    || stat.st_size > 2 * 1024 * 1024
                {
                    return Err(AppAccessError::Denied);
                }
                let mut bytes = Vec::new();
                if contents {
                    File::from(fd)
                        .take(2 * 1024 * 1024 + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|_| AppAccessError::Unavailable)?;
                }
                if bytes.len() > 2 * 1024 * 1024 {
                    return Err(AppAccessError::Denied);
                }
                return Ok(AppAsset {
                    bytes,
                    content_type,
                });
            }
        }
        Err(AppAccessError::Denied)
    }

    fn content_type(path: &str) -> Option<&'static str> {
        match Path::new(path)
            .extension()
            .and_then(|extension| extension.to_str())
        {
            Some("html") => Some("text/html; charset=utf-8"),
            Some("js" | "mjs") => Some("text/javascript; charset=utf-8"),
            Some("css") => Some("text/css; charset=utf-8"),
            Some("json" | "jsonl") => Some("application/json"),
            Some(
                "txt" | "log" | "md" | "env" | "toml" | "yaml" | "yml" | "ini" | "cfg" | "conf",
            ) => Some("text/plain; charset=utf-8"),
            Some("csv") => Some("text/csv; charset=utf-8"),
            Some("xml") => Some("application/xml"),
            Some("png") => Some("image/png"),
            Some("jpg" | "jpeg") => Some("image/jpeg"),
            Some("svg") => Some("image/svg+xml"),
            Some("webp") => Some("image/webp"),
            Some("gif") => Some("image/gif"),
            Some("pdf") => Some("application/pdf"),
            Some("sqlite" | "sqlite3" | "db") => Some("application/vnd.sqlite3"),
            _ => None,
        }
    }

    fn list_app_directory(fd: &rustix::fd::OwnedFd) -> Result<AppData, AppAccessError> {
        let directory = Dir::read_from(fd).map_err(|_| AppAccessError::Denied)?;
        let mut entries = Vec::new();
        for entry in directory {
            let entry = entry.map_err(|_| AppAccessError::Unavailable)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == "." || name == ".." {
                continue;
            }
            if entries.len() >= 1024 {
                break;
            }
            let is_directory = entry.file_type() == FileType::Directory;
            let size = if is_directory {
                0
            } else {
                match openat(
                    fd,
                    name.as_str(),
                    OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
                    Mode::empty(),
                ) {
                    Ok(child) => match fstat(&child) {
                        Ok(stat)
                            if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile =>
                        {
                            u64::try_from(stat.st_size.max(0)).unwrap_or(0)
                        }
                        _ => continue,
                    },
                    Err(_) => continue,
                }
            };
            entries.push(AppDataEntry {
                name,
                directory: is_directory,
                size,
            });
        }
        entries.sort_by(|a, b| {
            b.directory
                .cmp(&a.directory)
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(AppData::Directory(entries))
    }

    fn read_app_data(&self, app_id: &str, path: &str) -> Result<AppData, AppAccessError> {
        let Some(root) = self.data_root.as_ref() else {
            return Err(AppAccessError::Unavailable);
        };
        read_app_data_at(root, app_id, path)
    }

    fn app_storage(&self, app_id: &str) -> Result<AppStorageInfo, AppAccessError> {
        let Some(root) = self.data_root.as_ref() else {
            return Err(AppAccessError::Unavailable);
        };
        let used = measure_app_storage_usage(root, app_id)?;
        let (quota_bytes, dynamic) = match self.storage_quota_resolver.as_ref() {
            Some(resolve) => {
                let configured = resolve();
                let quota = rumahl_platform_web::app_storage::effective_app_storage_quota_at(
                    root, configured, used,
                );
                (quota, true)
            }
            None => (self.storage_quota, false),
        };
        Ok(AppStorageInfo {
            used_bytes: used,
            quota_bytes,
            dynamic,
        })
    }
}

/// Measures one app's data usage. On the device the privileged host broker
/// reads container-owned trees that the unprivileged platform service cannot
/// traverse (for example 0700 directories created by a container UID). The
/// local walk stays as the fallback for development and custom roots.
pub(crate) fn measure_app_storage_usage(root: &Path, app_id: &str) -> Result<u64, AppAccessError> {
    if root == Path::new("/apps")
        && let Some(result) = rumahl_platform_web::app_storage_usage(app_id)
    {
        return result.map_err(|()| AppAccessError::Unavailable);
    }
    app_storage_usage_at(root, app_id)
}

/// Measures the bytes below one app's data directory without following
/// symlinks. The walk is bounded; an incomplete measurement is an error so a
/// large or unreadable tree cannot be mistaken for an app below quota.
pub(crate) fn app_storage_usage_at(root: &Path, app_id: &str) -> Result<u64, AppAccessError> {
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::DIRECTORY;
    let root_fd = open(root, flags, Mode::empty()).map_err(|_| AppAccessError::Denied)?;
    let directory =
        openat(&root_fd, app_id, flags, Mode::empty()).map_err(|_| AppAccessError::Denied)?;
    let mut total = 0_u64;
    let mut seen = 0_usize;
    fn walk(
        fd: &rustix::fd::OwnedFd,
        depth: usize,
        total: &mut u64,
        seen: &mut usize,
    ) -> Result<(), AppAccessError> {
        if depth > MAX_USAGE_DEPTH {
            return Err(AppAccessError::Unavailable);
        }
        let entries = Dir::read_from(fd).map_err(|_| AppAccessError::Unavailable)?;
        for entry in entries {
            let entry = entry.map_err(|_| AppAccessError::Unavailable)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == "." || name == ".." {
                continue;
            }
            if *seen >= MAX_USAGE_INODES {
                return Err(AppAccessError::Unavailable);
            }
            *seen += 1;
            match entry.file_type() {
                FileType::Directory => {
                    let child = openat(
                        fd,
                        name.as_str(),
                        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::DIRECTORY,
                        Mode::empty(),
                    )
                    .map_err(|_| AppAccessError::Unavailable)?;
                    walk(&child, depth + 1, total, seen)?;
                }
                FileType::RegularFile => {
                    let child = openat(
                        fd,
                        name.as_str(),
                        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
                        Mode::empty(),
                    );
                    let child = child.map_err(|_| AppAccessError::Unavailable)?;
                    let stat = fstat(&child).map_err(|_| AppAccessError::Unavailable)?;
                    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
                        return Err(AppAccessError::Unavailable);
                    }
                    *total = total.saturating_add(u64::try_from(stat.st_size.max(0)).unwrap_or(0));
                }
                FileType::Unknown => return Err(AppAccessError::Unavailable),
                _ => {}
            }
        }
        Ok(())
    }
    walk(&directory, 0, &mut total, &mut seen)?;
    Ok(total)
}

fn read_app_data_at(root: &Path, app_id: &str, path: &str) -> Result<AppData, AppAccessError> {
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::DIRECTORY;
    let root_fd = open(root, flags, Mode::empty()).map_err(|_| AppAccessError::Denied)?;
    let mut directory =
        openat(&root_fd, app_id, flags, Mode::empty()).map_err(|_| AppAccessError::Denied)?;
    let mut components = path.split('/').filter(|component| !component.is_empty());
    let mut component = components.next();
    while let Some(part) = component {
        if part == "." || part == ".." || part.contains('\\') || part.contains('\0') {
            return Err(AppAccessError::Denied);
        }
        let following = components.next();
        if let Some(next) = following {
            directory = openat(&directory, part, flags, Mode::empty())
                .map_err(|_| AppAccessError::Denied)?;
            component = Some(next);
            continue;
        }
        if let Ok(final_directory) = openat(&directory, part, flags, Mode::empty()) {
            return PersistentApps::list_app_directory(&final_directory);
        }
        let fd = openat(
            &directory,
            part,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .map_err(|_| AppAccessError::Denied)?;
        let stat = fstat(&fd).map_err(|_| AppAccessError::Denied)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
            || stat.st_size > 2 * 1024 * 1024
        {
            return Err(AppAccessError::Denied);
        }
        let mut bytes = Vec::new();
        File::from(fd)
            .take(2 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| AppAccessError::Unavailable)?;
        if bytes.len() > 2 * 1024 * 1024 {
            return Err(AppAccessError::Denied);
        }
        let content_type = PersistentApps::content_type(part).unwrap_or("application/octet-stream");
        return Ok(AppData::File {
            bytes,
            content_type,
        });
    }
    PersistentApps::list_app_directory(&directory)
}

impl PersistentApps {
    fn catalog_entry(&self, app: &InstalledAppSnapshot) -> CatalogApp {
        let manifest_lifecycle = app.manifest().lifecycle();
        let lifecycle = self
            .root
            .parent()
            .map(|state_dir| {
                crate::app_lifecycle::resolve(
                    manifest_lifecycle,
                    state_dir,
                    &app.installation_id().to_string(),
                )
            })
            .unwrap_or(manifest_lifecycle);
        let system_service = matches!(app.manifest().system_kind(), Some(SystemAppKind::Service));
        let window_capable = app.manifest().stream_presentation().is_some()
            || app.manifest().runtime().container_http_endpoint().is_some()
            || Self::web_entry(app)
                .is_some_and(|path| self.read_asset(*app.installation_id(), path, false).is_ok());
        CatalogApp {
            id: app.identity().app_id().as_str().into(),
            installation_id: *app.installation_id(),
            title: app.manifest().display_name().into(),
            version: app.manifest().version().to_string(),
            launchable: !system_service && window_capable,
            background: app.manifest().runtime().kind() == RuntimeKind::Container
                && app.manifest().system_kind().is_none()
                && !window_capable,
            capabilities: app_capabilities(app),
            system_capabilities: app_system_capabilities(app),
            runtime: match app.manifest().runtime().kind() {
                RuntimeKind::Web => "web",
                RuntimeKind::Container => "container",
                RuntimeKind::Native => "native",
                RuntimeKind::Upstream => "upstream",
            }
            .into(),
            lifecycle: lifecycle.as_str().into(),
            connectors: app
                .manifest()
                .connectors()
                .iter()
                .map(|connector| connector.target().as_str().to_owned())
                .collect(),
            system: app
                .manifest()
                .system_kind()
                .map(|kind| kind.as_str().to_owned()),
        }
    }

    fn recovery_runtime_control(
        &self,
        installation: InstallationId,
    ) -> Result<RuntimeController, AppAccessError> {
        let adapters = self.runtime.clone().ok_or(AppAccessError::Unavailable)?;
        let snapshot = self
            .platform
            .load()
            .map_err(|_| AppAccessError::Unavailable)?
            .ok_or(AppAccessError::Unavailable)?;
        if !snapshot
            .installed_apps()
            .iter()
            .any(|app| app.installation_id() == &installation)
        {
            return Err(AppAccessError::Denied);
        }
        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();
        PlatformRecovery::new()
            .recover(&snapshot, &mut state, &mut grants)
            .map_err(|_| AppAccessError::Unavailable)?;
        Ok(RuntimeController::new(Arc::new(state), adapters))
    }
}

impl AppProvider for PersistentApps {
    fn register_local_session(&self, identity: ShellIdentity) -> bool {
        let Ok(accounts) = self.accounts.load() else {
            return false;
        };
        if !accounts
            .accounts()
            .get(&identity.user_id)
            .is_some_and(|account| account.can_authenticate())
        {
            return false;
        }
        let Ok(mut sessions) = self.local_sessions.lock() else {
            return false;
        };
        if sessions.len() >= 1024 {
            sessions.clear();
        }
        sessions.insert(identity.session_id, identity.user_id);
        true
    }

    fn end_local_session(&self, session: SessionId) {
        if let Ok(mut sessions) = self.local_sessions.lock() {
            sessions.remove(&session);
        }
    }

    fn catalog(&self, identity: ShellIdentity) -> Result<Vec<CatalogApp>, AppAccessError> {
        Ok(self
            .apps(identity)?
            .iter()
            .map(|app| self.catalog_entry(app))
            .collect())
    }

    fn recovery_catalog(&self) -> Result<Vec<CatalogApp>, AppAccessError> {
        let snapshot = self
            .platform
            .load()
            .map_err(|_| AppAccessError::Unavailable)?
            .ok_or(AppAccessError::Unavailable)?;
        let mut apps: Vec<InstalledAppSnapshot> = snapshot.installed_apps().to_vec();
        apps.sort_by(|left, right| {
            left.identity()
                .app_id()
                .as_str()
                .cmp(right.identity().app_id().as_str())
        });
        Ok(apps.iter().map(|app| self.catalog_entry(app)).collect())
    }

    fn recovery_runtime_status(
        &self,
        installation: InstallationId,
    ) -> Result<RuntimeState, AppAccessError> {
        runtime_state(
            self.recovery_runtime_control(installation)?
                .status(&installation),
        )
    }

    fn recovery_start_runtime(
        &self,
        installation: InstallationId,
    ) -> Result<RuntimeState, AppAccessError> {
        runtime_state(
            self.recovery_runtime_control(installation)?
                .start(&installation),
        )
    }

    fn recovery_stop_runtime(
        &self,
        installation: InstallationId,
    ) -> Result<RuntimeState, AppAccessError> {
        runtime_state(
            self.recovery_runtime_control(installation)?
                .stop(&installation),
        )
    }

    fn recovery_stop_stream(&self, installation: InstallationId) -> Result<bool, AppAccessError> {
        Ok(self
            .streams
            .as_ref()
            .is_some_and(|streams| streams.stop_installation_any(installation)))
    }
    fn entrypoint(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<String, AppAccessError> {
        let app = self.app(identity, installation)?;
        let path = Self::web_entry(&app).ok_or(AppAccessError::Denied)?;
        self.read_asset(installation, path, false)?;
        Ok(path.into())
    }
    fn stream_presentation(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<Option<StreamProfile>, AppAccessError> {
        let app = self.app(identity, installation)?;
        let background = self.background_granted(identity, *app.installation_id());
        Ok(app
            .manifest()
            .stream_presentation()
            .map(|stream| StreamProfile {
                app_entrypoint: stream.app_entrypoint().as_str().to_owned(),
                app_id: Some(app.identity().app_id().as_str().to_owned()),
                guest_chrome: app.manifest().runtime().kind() == RuntimeKind::Upstream,
                width: stream.preferred_size().map(|size| size.width()),
                height: stream.preferred_size().map(|size| size.height()),
                frame_rate: stream.preferred_frame_rate(),
                downloads_dir: None,
                startup_subapp: None,
                background,
            }))
    }
    fn start_stream(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        profile: &StreamProfile,
        previous: Option<&str>,
    ) -> Result<StreamSession, AppAccessError> {
        let app = self.app(identity, installation)?;
        let supervisor = self.streams.as_ref().ok_or(AppAccessError::Unavailable)?;
        supervisor
            .start(
                identity,
                installation,
                app.manifest().display_name(),
                profile,
                previous,
            )
            .map_err(|error| {
                eprintln!("rumahl platform: stream launch failed: {error}");
                AppAccessError::Unavailable
            })
    }
    fn surface_entrypoint(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        surface: &str,
    ) -> Result<String, AppAccessError> {
        let app = self.app(identity, installation)?;
        let path = Self::surface_entry(&app, surface).ok_or(AppAccessError::Denied)?;
        // Only the published web root is frameable; package secrets and
        // container artifacts stay unreachable even if declared.
        let entry = Self::web_entry(&app).ok_or(AppAccessError::Denied)?;
        let directory = entry
            .rsplit_once('/')
            .map_or("", |(directory, _)| directory);
        if !directory.is_empty() && !path.starts_with(&format!("{directory}/")) {
            return Err(AppAccessError::Denied);
        }
        self.read_asset(installation, path, false)?;
        Ok(path.into())
    }
    fn asset(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        path: &str,
    ) -> Result<AppAsset, AppAccessError> {
        let app = self.app(identity, installation)?;
        let entry = Self::web_entry(&app).ok_or(AppAccessError::Denied)?;
        // Only the web entrypoint's directory is published, not package secrets or artifacts.
        let directory = entry
            .rsplit_once('/')
            .map_or("", |(directory, _)| directory);
        if !directory.is_empty() && !path.starts_with(&format!("{directory}/")) {
            return Err(AppAccessError::Denied);
        }
        self.read_asset(installation, path, true)
    }
    fn settings(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<Vec<AppSettingInfo>, AppAccessError> {
        let app = self.app(identity, installation)?;
        Ok(
            crate::app_settings_schema::effective_settings(app.manifest())
                .into_iter()
                .map(|setting| AppSettingInfo {
                    key: setting.key().as_str().to_owned(),
                    title: setting.title().to_owned(),
                    description: setting.description().map(str::to_owned),
                    kind: setting.kind().as_str().to_owned(),
                    required: setting.is_required(),
                    options: match setting.kind() {
                        AppSettingKind::Select { options } => options
                            .iter()
                            .map(|option| AppSettingOptionInfo {
                                value: option.value().to_owned(),
                                label: option.label().to_owned(),
                            })
                            .collect(),
                        _ => Vec::new(),
                    },
                    environment: setting
                        .environment()
                        .map(|environment| environment.as_str().to_owned()),
                    default: setting.default_value().map(|default| match default {
                        rumahl_core::AppSettingDefault::Text(value)
                        | rumahl_core::AppSettingDefault::Select(value) => {
                            serde_json::Value::String(value.clone())
                        }
                        rumahl_core::AppSettingDefault::Number(value) => value
                            .parse::<f64>()
                            .ok()
                            .and_then(serde_json::Number::from_f64)
                            .map(serde_json::Value::Number)
                            .unwrap_or_else(|| serde_json::Value::String(value.clone())),
                        rumahl_core::AppSettingDefault::Boolean(value) => {
                            serde_json::Value::Bool(*value)
                        }
                    }),
                })
                .collect(),
        )
    }
    fn app_settings_values(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<HashMap<String, serde_json::Value>, AppAccessError> {
        self.app_settings_values_impl(identity, installation)
    }
    fn app_setting_secrets(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<Vec<String>, AppAccessError> {
        self.app_setting_secrets_impl(identity, installation)
    }
    fn update_app_settings(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        values: HashMap<String, serde_json::Value>,
    ) -> Result<(), AppAccessError> {
        self.update_app_settings_impl(identity, installation, values)
    }
    fn app_network_origins(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<Vec<rumahl_platform_web::AppNetworkOrigin>, AppAccessError> {
        self.app_network_origins_impl(identity, installation)
    }
    fn grant_app_network(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        origin: &str,
        validity: rumahl_platform_web::GrantValidityChoice,
        allow_private: bool,
    ) -> Result<rumahl_platform_web::AppNetworkOrigin, AppAccessError> {
        self.grant_app_network_impl(identity, installation, origin, validity, allow_private)
    }
    fn revoke_app_network(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        origin: &str,
    ) -> Result<(), AppAccessError> {
        self.revoke_app_network_impl(identity, installation, origin)
    }
    fn prepare_app_network(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        request: &rumahl_platform_web::AppNetworkRequest,
    ) -> Result<rumahl_platform_web::PreparedNetworkRequest, rumahl_platform_web::AppNetworkError>
    {
        self.prepare_app_network_impl(identity, installation, request)
    }
    fn container_endpoint(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<Option<ContainerEndpointInfo>, AppAccessError> {
        let app = self.app(identity, installation)?;
        Ok(app
            .manifest()
            .runtime()
            .container_http_endpoint()
            .map(|(_, http)| ContainerEndpointInfo {
                path: http.path().to_owned(),
            }))
    }
    fn data(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        path: &str,
    ) -> Result<AppData, AppAccessError> {
        let app = self.app(identity, installation)?;
        self.read_app_data(app.identity().app_id().as_str(), path)
    }
    fn runtime_status(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<RuntimeState, AppAccessError> {
        runtime_state(
            self.runtime_control(identity, installation)?
                .status(&installation),
        )
    }

    fn runtime_usage(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<Option<rumahl_core::RuntimeUsage>, AppAccessError> {
        self.runtime_control(identity, installation)?
            .usage(&installation)
            .map_err(|_| AppAccessError::Unavailable)
    }

    fn runtime_logs(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        query: &RuntimeLogQuery,
    ) -> Result<RuntimeLogPage, AppAccessError> {
        let app = self.app(identity, installation)?;
        if app.manifest().runtime().kind() != RuntimeKind::Container {
            return Err(AppAccessError::Denied);
        }
        self.runtime_control(identity, installation)?
            .logs(&installation, query)
            .map_err(|_| AppAccessError::Unavailable)
    }
    fn start_runtime(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<RuntimeState, AppAccessError> {
        runtime_state(
            self.runtime_control(identity, installation)?
                .start(&installation),
        )
    }
    fn stop_stream(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<(), AppAccessError> {
        self.app(identity, installation)?;
        if let Some(streams) = self.streams.as_ref() {
            streams.stop_installation(&identity, installation);
        }
        Ok(())
    }

    fn dependents(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<Vec<AppDependency>, AppAccessError> {
        self.authenticate(identity)?;
        let snapshot = self
            .platform
            .load()
            .map_err(|_| AppAccessError::Unavailable)?
            .ok_or(AppAccessError::Unavailable)?;
        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();
        PlatformRecovery::new()
            .recover(&snapshot, &mut state, &mut grants)
            .map_err(|_| AppAccessError::Unavailable)?;
        let target = state
            .installed_apps()
            .get_by_installation_id(&installation)
            .cloned()
            .ok_or(AppAccessError::Denied)?;
        let provided = target.manifest().provided_capabilities();
        let apps = state.installed_apps().apps();
        let mut dependents = Vec::new();
        for other in apps {
            if other.installation_id() == &installation {
                continue;
            }
            let stranded = other
                .manifest()
                .required_system_capabilities()
                .any(|capability| {
                    provided.contains(&capability)
                        && !apps.iter().any(|candidate| {
                            candidate.installation_id() != &installation
                                && candidate
                                    .manifest()
                                    .provided_capabilities()
                                    .contains(&capability)
                        })
                });
            if stranded {
                dependents.push(AppDependency {
                    id: other.identity().app_id().to_string(),
                    title: other.manifest().display_name().to_owned(),
                    installation_id: other.identity().installation_id().to_string(),
                });
            }
        }
        Ok(dependents)
    }

    fn uninstall_cascade(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<(), AppAccessError> {
        let dependents = self.dependents(identity, installation)?;
        for dependent in dependents {
            let id = InstallationId::parse(&dependent.installation_id)
                .map_err(|_| AppAccessError::Unavailable)?;
            self.uninstall_app(identity, id)?;
        }
        self.uninstall_app(identity, installation)
    }

    fn start_runtime_with_progress(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        progress: rumahl_platform_web::AppProgressReporter,
    ) -> Result<RuntimeState, AppAccessError> {
        let control = self.runtime_control(identity, installation)?;
        let runtime_progress: rumahl_core::RuntimeProgressReporter =
            std::sync::Arc::new(move |percent, detail| {
                let percent = u16::from(percent.min(100));
                let mapped = (8 + percent * 87 / 100) as u8;
                let update = rumahl_platform_web::AppProgressUpdate::new(
                    rumahl_platform_web::AppOperationStage::Starting,
                    mapped,
                )
                .with_detail(if detail.trim().is_empty() {
                    "Starting app"
                } else {
                    detail.trim()
                });
                progress(update);
            });
        runtime_state(control.start_with_progress(&installation, &runtime_progress))
    }

    fn stop_runtime(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<RuntimeState, AppAccessError> {
        runtime_state(
            self.runtime_control(identity, installation)?
                .stop(&installation),
        )
    }
    fn uninstall_app(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<(), AppAccessError> {
        self.app(identity, installation)?;
        // A live stream keeps the native runtime busy; end it before the
        // uninstall plan asks the runtime to stop.
        if let Some(streams) = self.streams.as_ref() {
            streams.stop_installation(&identity, installation);
        }
        let state_dir = self.root.parent().ok_or_else(|| AppAccessError::Action {
            code: "platform-state-unavailable".to_owned(),
            detail: None,
            retryable: true,
        })?;
        crate::install::uninstall_package_dir(state_dir, &installation)
            .map_err(|error| install_error(&error))?;
        self.clear_app_configuration(&installation);
        rumahl_platform_web::app_memory::clear_app_memory_limit(
            state_dir,
            &installation.to_string(),
        );
        Ok(())
    }
    fn import_package(
        &self,
        identity: ShellIdentity,
        files: Vec<PackageUploadFile>,
        allow_unsigned: bool,
    ) -> Result<ImportedApp, AppAccessError> {
        self.import_package_with_progress(identity, files, allow_unsigned, None)
    }
    fn import_package_with_progress(
        &self,
        _identity: ShellIdentity,
        files: Vec<PackageUploadFile>,
        allow_unsigned: bool,
        progress: Option<AppProgressReporter>,
    ) -> Result<ImportedApp, AppAccessError> {
        let state_dir = self.root.parent().ok_or_else(|| AppAccessError::Action {
            code: "platform-state-unavailable".to_owned(),
            detail: None,
            retryable: true,
        })?;
        check_install_space(state_dir, &files)?;
        let _ = std::fs::write(state_dir.join("last-import-stage"), b"started");
        if let Some(reporter) = &progress {
            reporter(
                rumahl_platform_web::AppProgressUpdate::new(AppOperationStage::Staging, 1)
                    .with_detail("Preparing package files"),
            );
        }
        let staging = state_dir.join("import-staging").join(format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0)
        ));
        let result = write_staging(&staging, &files, progress.as_ref())
            .map_err(|error| match error {
                AppAccessError::Unavailable => AppAccessError::Action {
                    code: "package-staging-failed".to_owned(),
                    detail: std::fs::read_to_string(state_dir.join("last-import-error"))
                        .ok()
                        .map(|value| value.chars().take(1200).collect::<String>()),
                    retryable: true,
                },
                other => other,
            })
            .and_then(|()| {
                if let Some(reporter) = &progress {
                    reporter(
                        rumahl_platform_web::AppProgressUpdate::new(
                            AppOperationStage::Verifying,
                            10,
                        )
                        .with_detail("Checking package signature and contents"),
                    );
                }
                crate::install::install_package_dir_consented_with_progress(
                    state_dir,
                    &staging,
                    allow_unsigned,
                    progress.clone(),
                )
                .map_err(|error| {
                    // Keep the concrete failure available for local diagnosis.
                    let _ =
                        std::fs::write(state_dir.join("last-import-error"), format!("{error:?}"));
                    install_error(&error)
                })
            });
        let _ = std::fs::remove_dir_all(&staging);
        let info = result?;
        Ok(ImportedApp {
            id: info.app_id,
            installation_id: info.installation_id,
            title: info.title,
            version: info.version,
        })
    }
    fn invoke_capability(
        &self,
        identity: ShellIdentity,
        capability: String,
        resource: Option<CapabilityResource>,
    ) -> Result<CapabilityResult, AppAccessError> {
        self.authenticate(identity)?;
        let snapshot = self
            .platform
            .load()
            .map_err(|_| AppAccessError::Unavailable)?
            .ok_or(AppAccessError::Unavailable)?;
        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();
        PlatformRecovery::new()
            .recover(&snapshot, &mut state, &mut grants)
            .map_err(|_| AppAccessError::Unavailable)?;
        let (capabilities, access) =
            build_capability_registries(&state).map_err(|_| AppAccessError::Unavailable)?;
        let capability = CapabilityId::parse(capability).map_err(|_| AppAccessError::Denied)?;
        let Some(provider) = capabilities
            .providers_for(&capability)
            .into_iter()
            .next()
            .cloned()
        else {
            return Err(AppAccessError::Denied);
        };
        let resource = match resource {
            None => None,
            Some(resource) => Some(ResourceRef::new(
                ResourceNamespace::parse(resource.namespace).map_err(|_| AppAccessError::Denied)?,
                ResourceKind::parse(resource.kind).map_err(|_| AppAccessError::Denied)?,
                ResourceKey::parse(resource.key).map_err(|_| AppAccessError::Denied)?,
            )),
        };
        let provider_identity = provider.identity().clone();
        let Identity::App(provider_app) = &provider_identity else {
            return Err(AppAccessError::Denied);
        };
        let provider_installation = *provider_app.installation_id();
        let web_provider = state
            .installed_apps()
            .get_by_installation_id(&provider_installation)
            .is_some_and(|app| app.manifest().runtime().kind() == RuntimeKind::Web);

        let context =
            OperationContext::for_user(UserIdentity::new(identity.user_id), identity.session_id);
        let invocation = CapabilityInvocation::new(context, provider);

        // A web provider runs only in the shell's iframe and has no live channel,
        // so the shell delivers the invocation to the frame.
        if web_provider {
            let decision = CapabilityInvoker::new()
                .authorize(
                    &invocation,
                    resource,
                    &capabilities,
                    &access,
                    grants.grants(),
                )
                .map_err(|_| AppAccessError::Denied)?;
            return Ok(match decision {
                AuthorizationDecision::Allow => CapabilityResult {
                    outcome: CapabilityOutcome::Invoked,
                    result: None,
                    browser: Some(BrowserDelivery {
                        app_id: provider_app.app_id().as_str().to_owned(),
                        installation_id: provider_installation.to_string(),
                    }),
                },
                _ => CapabilityResult {
                    outcome: CapabilityOutcome::Denied,
                    result: None,
                    browser: None,
                },
            });
        }

        // A container/backend provider needs the runtime adapters to reach its
        // live channel; a web provider was already handled above.
        let adapters = self.runtime.clone().ok_or(AppAccessError::Unavailable)?;
        match CapabilityInvoker::new().invoke(
            &invocation,
            resource,
            &state,
            &capabilities,
            &access,
            grants.grants(),
            &adapters,
        ) {
            Ok(CapabilityInvocationOutcome::Invoked(result)) => Ok(CapabilityResult {
                outcome: CapabilityOutcome::Invoked,
                result: (!result.is_empty()).then(|| result.into_payload()),
                browser: None,
            }),
            Ok(CapabilityInvocationOutcome::NotAuthorized(_)) => Ok(CapabilityResult {
                outcome: CapabilityOutcome::Denied,
                result: None,
                browser: None,
            }),
            Err(_) => Err(AppAccessError::Denied),
        }
    }
    fn app_grants(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<AppGrantState, AppAccessError> {
        self.app_grant_state(identity, installation)
    }
    fn issue_app_grant(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        issue: &GrantIssue,
    ) -> Result<AppGrantInfo, AppAccessError> {
        PersistentApps::issue_app_grant(self, identity, installation, issue)
    }
    fn revoke_app_grant(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        grant_id: &str,
    ) -> Result<(), AppAccessError> {
        PersistentApps::revoke_app_grant(self, identity, installation, grant_id)
    }
    fn app_file(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        access: &AppFileAccess,
    ) -> Result<AppFileOutcome, AppAccessError> {
        self.app_file_access(identity, installation, access)
    }
    fn personal_files_usage(
        &self,
        identity: ShellIdentity,
        _installation: InstallationId,
    ) -> Result<u64, AppAccessError> {
        self.authenticate(identity)?;
        let files = self.files.as_ref().ok_or(AppAccessError::Unavailable)?;
        files
            .usage(identity.user_id)
            .map_err(|_| AppAccessError::Unavailable)
    }
    fn personal_files_entry(
        &self,
        identity: ShellIdentity,
        _installation: InstallationId,
        key: &str,
    ) -> Result<rumahl_core::PersonalFile, AppAccessError> {
        self.authenticate(identity)?;
        let files = self.files.as_ref().ok_or(AppAccessError::Unavailable)?;
        files
            .entry(identity.user_id, key)
            .map_err(|_| AppAccessError::Denied)
    }
    fn resolve_channel_path(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        path: &str,
    ) -> Result<String, AppAccessError> {
        self.resolve_channel_file(identity, installation, path)
    }
    fn app_runtime_environment(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<AppRuntimeEnvironment, AppAccessError> {
        self.app_runtime_environment(identity, installation)
    }
    fn app_storage(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<AppStorageInfo, AppAccessError> {
        self.authenticate(identity)?;
        let app = self.app(identity, installation)?;
        self.app_storage(app.identity().app_id().as_str())
    }
    fn app_environment(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<Vec<rumahl_platform_web::AppEnvironmentEntry>, AppAccessError> {
        self.authenticate(identity)?;
        self.app_environment_impl(identity, installation)
    }
    fn update_app_environment(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        entries: Vec<rumahl_platform_web::AppEnvironmentEntry>,
    ) -> Result<rumahl_platform_web::AppEnvironmentUpdate, AppAccessError> {
        self.authenticate(identity)?;
        self.update_app_environment_impl(identity, installation, entries)
    }
    fn app_lifecycle(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<String, AppAccessError> {
        self.authenticate(identity)?;
        self.app_lifecycle_impl(identity, installation)
    }
    fn update_app_lifecycle(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        lifecycle: &str,
    ) -> Result<String, AppAccessError> {
        self.authenticate(identity)?;
        self.update_app_lifecycle_impl(identity, installation, lifecycle)
    }
    fn app_service_ports(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<Vec<rumahl_platform_web::AppServicePort>, AppAccessError> {
        self.authenticate(identity)?;
        self.app_service_ports_impl(identity, installation)
    }
    fn update_app_service_ports(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        changes: Vec<rumahl_platform_web::AppServicePortChange>,
    ) -> Result<rumahl_platform_web::AppServicePortUpdate, AppAccessError> {
        self.authenticate(identity)?;
        self.update_app_service_ports_impl(identity, installation, changes)
    }
    fn set_app_memory_limit(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        limit_bytes: u64,
    ) -> Result<(), AppAccessError> {
        let control = self.runtime_control(identity, installation)?;
        control
            .update_memory_limit(&installation, limit_bytes)
            .map_err(|error| runtime_error(&error))
    }
    fn auto_grow_app_memory_limits(&self, state_dir: &Path) -> Vec<String> {
        let Ok(Some(snapshot)) = self.platform.load() else {
            return Vec::new();
        };
        let mut grown = Vec::new();
        for app in snapshot.installed_apps().iter() {
            if app.manifest().runtime().kind() != RuntimeKind::Container {
                continue;
            }
            let installation = *app.identity().installation_id();
            let key = installation.to_string();
            // Only explicitly limited apps below the full app budget need
            // monitoring; automatic limits already use the complete budget.
            let info = rumahl_platform_web::app_memory::app_memory_info(state_dir, &key);
            if info.limit_bytes >= info.maximum_bytes {
                continue;
            }
            let Ok(control) = self.recovery_runtime_control(installation) else {
                continue;
            };
            if !matches!(control.status(&installation), Ok(RuntimeStatus::Running)) {
                continue;
            }
            let Ok(Some(usage)) = control.usage(&installation) else {
                continue;
            };
            let Some(next) = rumahl_platform_web::app_memory::planned_app_memory_growth(
                state_dir,
                &key,
                usage.memory_bytes,
            ) else {
                continue;
            };
            let previous =
                rumahl_platform_web::app_memory::configured_app_memory_limit(state_dir, &key);
            if rumahl_platform_web::app_memory::set_configured_app_memory_limit(
                state_dir,
                &key,
                Some(next),
            )
            .is_err()
            {
                continue;
            }
            if control.update_memory_limit(&installation, next).is_ok() {
                grown.push(key);
            } else {
                let _ = rumahl_platform_web::app_memory::set_configured_app_memory_limit(
                    state_dir, &key, previous,
                );
            }
        }
        grown
    }
    fn session_ended(&self, session: rumahl_core::SessionId) {
        self.end_session(session);
        self.end_network_session(session);
    }
}

/// Writes uploaded package files into a fresh owner-only staging directory.
fn write_staging(
    dir: &Path,
    files: &[PackageUploadFile],
    progress: Option<&AppProgressReporter>,
) -> Result<(), AppAccessError> {
    let fail = |error: std::io::Error| {
        if let Some(state_dir) = dir.parent().and_then(Path::parent) {
            let _ = std::fs::write(state_dir.join("last-import-error"), error.to_string());
        }
        AppAccessError::Unavailable
    };
    std::fs::create_dir_all(dir).map_err(fail)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(fail)?;
    let total_bytes: usize = files
        .iter()
        .map(|file| file.bytes.len())
        .sum::<usize>()
        .max(1);
    let mut written = 0usize;
    for (index, file) in files.iter().enumerate() {
        let target = dir.join(&file.path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(fail)?;
        }
        std::fs::write(&target, &file.bytes).map_err(fail)?;
        written += file.bytes.len();
        if let Some(reporter) = progress {
            let percent = 2 + ((written * 6 / total_bytes).min(6)) as u8;
            reporter(
                rumahl_platform_web::AppProgressUpdate::new(AppOperationStage::Staging, percent)
                    .with_detail(format!(
                        "Preparing package files ({}/{})",
                        index + 1,
                        files.len()
                    )),
            );
        }
    }
    Ok(())
}

const INSTALL_SPACE_RESERVE: u64 = 512 * 1024 * 1024;
const CONTAINER_PULL_HEADROOM: u64 = 2 * 1024 * 1024 * 1024;

fn stored_bytes(files: &[PackageUploadFile]) -> u64 {
    files.iter().fold(0_u64, |total, file| {
        total.saturating_add(file.bytes.len() as u64)
    })
}

fn package_runtime_kind(files: &[PackageUploadFile]) -> Option<(String, bool)> {
    let manifest = files.iter().find(|file| file.path == "package.json")?;
    let value: serde_json::Value = serde_json::from_slice(&manifest.bytes).ok()?;
    let runtime = value
        .get("app")
        .and_then(|app| app.get("runtime"))
        .and_then(|runtime| runtime.get("kind"))
        .and_then(|kind| kind.as_str())?;
    let services = value
        .get("app")
        .and_then(|app| app.get("runtime"))
        .and_then(|runtime| runtime.get("services"))
        .and_then(|services| services.as_array())
        .is_some_and(|services| !services.is_empty());
    Some((runtime.to_owned(), services))
}

fn format_storage_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["MB", "GB", "TB"];
    let mut value = bytes as f64 / (1024.0 * 1024.0);
    let mut unit = UNITS[0];
    for candidate in UNITS {
        if value < 1024.0 {
            unit = candidate;
            break;
        }
        value /= 1024.0;
        unit = candidate;
    }
    format!("{value:.1} {unit}")
}

fn check_install_space(
    state_dir: &Path,
    files: &[PackageUploadFile],
) -> Result<(), AppAccessError> {
    let Some(available) = rumahl_platform_web::available_bytes(state_dir) else {
        return Ok(());
    };
    let upload = stored_bytes(files);
    let (runtime, registry_services) =
        package_runtime_kind(files).unwrap_or((String::new(), false));
    let container = runtime == "container";
    let mut required = INSTALL_SPACE_RESERVE.saturating_add(upload.saturating_mul(2));
    if container {
        required = required.saturating_add(if registry_services {
            CONTAINER_PULL_HEADROOM
        } else {
            upload
        });
    }
    if available < required {
        return Err(AppAccessError::Action {
            code: "storage-full".to_owned(),
            detail: Some(format!(
                "{} available, {} needed for this installation",
                format_storage_bytes(available),
                format_storage_bytes(required)
            )),
            retryable: true,
        });
    }
    Ok(())
}

fn runtime_state(
    result: Result<RuntimeStatus, RuntimeRoutingError>,
) -> Result<RuntimeState, AppAccessError> {
    match result {
        Ok(RuntimeStatus::Running | RuntimeStatus::Starting) => Ok(RuntimeState::Running),
        Ok(RuntimeStatus::Stopped | RuntimeStatus::Stopping | RuntimeStatus::Failed) => {
            Ok(RuntimeState::Stopped)
        }
        Err(error) => Err(runtime_error(&error)),
    }
}

fn error_chain_text(error: &(dyn std::error::Error + 'static)) -> String {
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

fn runtime_error(error: &RuntimeRoutingError) -> AppAccessError {
    match error {
        RuntimeRoutingError::TargetIsNotApp | RuntimeRoutingError::AppNotInstalled => {
            AppAccessError::Action {
                code: "app-not-installed".to_owned(),
                detail: Some(error.to_string()),
                retryable: false,
            }
        }
        RuntimeRoutingError::AdapterNotRegistered(_) => AppAccessError::Action {
            code: "runtime-unavailable".to_owned(),
            detail: Some(error.to_string()),
            retryable: true,
        },
        RuntimeRoutingError::AdapterFailed(failure) => {
            let detail = error_chain_text(error);
            let (code, retryable) = match failure {
                RuntimeAdapterError::Unavailable => ("runtime-unavailable", true),
                RuntimeAdapterError::Rejected => ("runtime-rejected", false),
                RuntimeAdapterError::Failed => ("runtime-operation-failed", true),
                RuntimeAdapterError::FailedWithDetail(cause) => {
                    if cause.contains("app-endpoint-not-ready") {
                        ("app-endpoint-not-ready", true)
                    } else if cause.contains("image-pull-timeout")
                        || cause.contains("runtime-command-timeout")
                        || cause.contains("timed out")
                    {
                        ("runtime-timeout", true)
                    } else if cause.contains("docker-unavailable")
                        || cause.contains("socket connection failed")
                    {
                        ("runtime-unavailable", true)
                    } else if cause.contains("rejected") {
                        ("runtime-rejected", false)
                    } else {
                        ("runtime-operation-failed", true)
                    }
                }
            };
            AppAccessError::Action {
                code: code.to_owned(),
                detail: match failure {
                    RuntimeAdapterError::FailedWithDetail(cause) => Some(cause.clone()),
                    _ => Some(detail),
                },
                retryable,
            }
        }
    }
}

fn package_import_error(error: &PackageImportError) -> AppAccessError {
    let detail = Some(error_chain_text(error));
    match error {
        PackageImportError::Verification(_) => AppAccessError::Action {
            code: "package-signature-invalid".to_owned(),
            detail,
            retryable: false,
        },
        PackageImportError::Manifest(_) => AppAccessError::Action {
            code: "package-manifest-invalid".to_owned(),
            detail,
            retryable: false,
        },
        PackageImportError::Publisher(_) | PackageImportError::NativePublisher(_) => {
            AppAccessError::Action {
                code: "package-publish-failed".to_owned(),
                detail,
                retryable: false,
            }
        }
        PackageImportError::Upstream(_) => AppAccessError::Action {
            code: "app-runtime-install-failed".to_owned(),
            detail,
            retryable: false,
        },
        PackageImportError::ImageImport(_) => AppAccessError::Action {
            code: "image-import-failed".to_owned(),
            detail,
            retryable: true,
        },
        PackageImportError::Journal(_) => AppAccessError::Action {
            code: "operation-journal-failed".to_owned(),
            detail,
            retryable: true,
        },
        PackageImportError::Install(runner) => runner_error(runner.as_ref()),
        PackageImportError::UnsupportedRuntime(_) => AppAccessError::Action {
            code: "app-runtime-unsupported".to_owned(),
            detail,
            retryable: false,
        },
        PackageImportError::UnsupportedUpdateRuntime(_) => AppAccessError::Action {
            code: "app-update-unsupported".to_owned(),
            detail,
            retryable: false,
        },
        PackageImportError::UpstreamDistributionPending(_) => AppAccessError::Action {
            code: "app-distribution-unavailable".to_owned(),
            detail,
            retryable: false,
        },
        PackageImportError::AlreadyInstalled(_) => AppAccessError::Action {
            code: "app-already-installed".to_owned(),
            detail,
            retryable: false,
        },
        PackageImportError::UpdateRolledBack(_) => AppAccessError::Action {
            code: "app-update-rolled-back".to_owned(),
            detail,
            retryable: false,
        },
        PackageImportError::MissingWebEntrypoint => AppAccessError::Action {
            code: "package-missing-entrypoint".to_owned(),
            detail,
            retryable: false,
        },
        PackageImportError::MissingContainerArtifact => AppAccessError::Action {
            code: "package-missing-container-artifact".to_owned(),
            detail,
            retryable: false,
        },
        PackageImportError::PublisherNotAllowed => AppAccessError::Action {
            code: "publisher-not-allowed".to_owned(),
            detail: Some("the device policy does not allow this publisher".to_owned()),
            retryable: false,
        },
    }
}

fn runner_error(error: &AppOperationRunnerError) -> AppAccessError {
    let detail = Some(error_chain_text(error));
    match error {
        AppOperationRunnerError::RuntimeProvider(cause) => {
            if let Some(runtime) = cause.downcast_ref::<crate::install::PlatformRuntimeError>() {
                return runtime_provider_error(runtime, detail);
            }
            AppAccessError::Action {
                code: "runtime-operation-failed".to_owned(),
                detail,
                retryable: true,
            }
        }
        AppOperationRunnerError::DatabaseProvider(_) => AppAccessError::Action {
            code: "app-database-setup-failed".to_owned(),
            detail,
            retryable: false,
        },
        AppOperationRunnerError::OidcProvisioning(_) => AppAccessError::Action {
            code: "app-login-setup-failed".to_owned(),
            detail,
            retryable: false,
        },
        AppOperationRunnerError::RuntimeSecretDelivery(_) => AppAccessError::Action {
            code: "app-secret-delivery-failed".to_owned(),
            detail,
            retryable: false,
        },
        AppOperationRunnerError::SnapshotRepository(_) => AppAccessError::Action {
            code: "platform-state-save-failed".to_owned(),
            detail,
            retryable: true,
        },
        AppOperationRunnerError::Journal(_) => AppAccessError::Action {
            code: "operation-journal-failed".to_owned(),
            detail,
            retryable: true,
        },
        AppOperationRunnerError::AppLifecycle(_) => AppAccessError::Action {
            code: "app-state-invalid".to_owned(),
            detail,
            retryable: false,
        },
        _ => AppAccessError::Action {
            code: "operation-failed".to_owned(),
            detail,
            retryable: false,
        },
    }
}

fn runtime_provider_error(
    error: &crate::install::PlatformRuntimeError,
    fallback_detail: Option<String>,
) -> AppAccessError {
    use crate::install::PlatformRuntimeError;
    match error {
        PlatformRuntimeError::Supervisor(supervisor) => match supervisor {
            UnixAppRuntimeProviderError::RejectedWithReason { code, detail } => {
                AppAccessError::Action {
                    code: code.clone(),
                    detail: Some(if detail.is_empty() {
                        fallback_detail.unwrap_or_else(|| error.to_string())
                    } else {
                        detail.clone()
                    }),
                    retryable: true,
                }
            }
            UnixAppRuntimeProviderError::Rejected => AppAccessError::Action {
                code: "runtime-operation-rejected".to_owned(),
                detail: fallback_detail.or_else(|| Some(error.to_string())),
                retryable: true,
            },
            UnixAppRuntimeProviderError::Connect(_)
            | UnixAppRuntimeProviderError::ConfigureConnection(_) => AppAccessError::Action {
                code: "runtime-supervisor-unavailable".to_owned(),
                detail: Some(error_chain_text(error)),
                retryable: true,
            },
            UnixAppRuntimeProviderError::Read(_) | UnixAppRuntimeProviderError::Write(_) => {
                AppAccessError::Action {
                    code: "runtime-communication-failed".to_owned(),
                    detail: Some(error_chain_text(error)),
                    retryable: true,
                }
            }
            UnixAppRuntimeProviderError::ConflictingReplay => AppAccessError::Action {
                code: "runtime-conflict".to_owned(),
                detail: Some(error_chain_text(error)),
                retryable: false,
            },
            UnixAppRuntimeProviderError::UnexpectedPeerUid { .. } => AppAccessError::Action {
                code: "runtime-authentication-failed".to_owned(),
                detail: Some(error_chain_text(error)),
                retryable: false,
            },
            UnixAppRuntimeProviderError::InvalidRequest
            | UnixAppRuntimeProviderError::InvalidResponse
            | UnixAppRuntimeProviderError::PeerCredentials(_) => AppAccessError::Action {
                code: "runtime-invalid-response".to_owned(),
                detail: Some(error_chain_text(error)),
                retryable: true,
            },
        },
        PlatformRuntimeError::QuotaExceeded => AppAccessError::Action {
            code: "app-storage-quota-exceeded".to_owned(),
            detail: Some(error.to_string()),
            retryable: false,
        },
        PlatformRuntimeError::StorageUnavailable => AppAccessError::Action {
            code: "app-storage-unavailable".to_owned(),
            detail: Some(error.to_string()),
            retryable: true,
        },
        PlatformRuntimeError::AppData(_) => AppAccessError::Action {
            code: "app-storage-unavailable".to_owned(),
            detail: Some(error_chain_text(error)),
            retryable: false,
        },
        PlatformRuntimeError::StateUnavailable => AppAccessError::Action {
            code: "runtime-state-unavailable".to_owned(),
            detail: Some(error.to_string()),
            retryable: true,
        },
        PlatformRuntimeError::EndpointUnavailable => AppAccessError::Action {
            code: "app-endpoint-unavailable".to_owned(),
            detail: Some(error.to_string()),
            retryable: true,
        },
    }
}

fn install_error(error: &crate::install::InstallError) -> AppAccessError {
    use crate::install::InstallError;
    match error {
        InstallError::MissingEnv(name) => AppAccessError::Action {
            code: "install-configuration-missing".to_owned(),
            detail: Some(format!("missing platform setting {name}")),
            retryable: false,
        },
        InstallError::InvalidEnv(name) => AppAccessError::Action {
            code: "install-configuration-invalid".to_owned(),
            detail: Some(format!("invalid platform setting {name}")),
            retryable: false,
        },
        InstallError::Io(cause) => AppAccessError::Action {
            code: if cause.kind() == std::io::ErrorKind::StorageFull {
                "storage-full".to_owned()
            } else {
                "storage-write-failed".to_owned()
            },
            detail: Some(error_chain_text(error)),
            retryable: true,
        },
        InstallError::Provider(cause) => {
            if let Some(runtime) = cause.downcast_ref::<crate::install::PlatformRuntimeError>() {
                return runtime_provider_error(runtime, Some(error_chain_text(error)));
            }
            AppAccessError::Action {
                code: "install-provider-failed".to_owned(),
                detail: Some(error_chain_text(error)),
                retryable: false,
            }
        }
        InstallError::Importer(_) => AppAccessError::Action {
            code: "package-tooling-unavailable".to_owned(),
            detail: Some(error_chain_text(error)),
            retryable: false,
        },
        InstallError::Import(cause) => package_import_error(cause),
        InstallError::Recovery(_) => AppAccessError::Action {
            code: "platform-state-recovery-failed".to_owned(),
            detail: Some(error_chain_text(error)),
            retryable: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn setup() -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        let app = temp.path().join("com.rumahl.notes");
        std::fs::create_dir_all(app.join("docs")).unwrap();
        std::fs::write(app.join("notes.txt"), b"hello").unwrap();
        std::fs::write(app.join("docs/readme.md"), b"# readme").unwrap();
        temp
    }

    #[test]
    fn local_cli_session_authenticates_without_persisting_a_browser_session() {
        let temp = tempfile::tempdir().unwrap();
        let accounts_path = temp.path().join("accounts.sqlite");
        let platform_path = temp.path().join("platform.sqlite");
        let repository = SqliteAccountStateRepository::open(&accounts_path).unwrap();
        let mut state = repository.load().unwrap();
        let user_id = state.create_account("alice", "Alice").unwrap();
        repository.store(&state).unwrap();
        let apps = PersistentApps::open(&accounts_path, &platform_path, temp.path().join("assets"))
            .unwrap();
        let identity = ShellIdentity {
            user_id,
            session_id: SessionId::new(),
        };
        assert!(apps.authenticate(identity).is_err());
        assert!(apps.register_local_session(identity));
        assert!(apps.authenticate(identity).is_ok());
        assert_eq!(apps.accounts.load().unwrap().sessions().len(), 0);
        apps.end_local_session(identity.session_id);
        assert!(apps.authenticate(identity).is_err());
    }

    #[test]
    fn measures_app_storage_without_following_symlinks() {
        let temp = setup();
        let app = temp.path().join("com.rumahl.notes");
        // A symlink to a large file outside the app must not count.
        let outside = temp.path().join("outside.bin");
        std::fs::write(&outside, vec![0_u8; 4096]).unwrap();
        symlink(&outside, app.join("docs/escape.bin")).unwrap();

        let used = app_storage_usage_at(temp.path(), "com.rumahl.notes").unwrap();

        assert_eq!(used, 5 + 8);
        // Unknown installations are not measurements.
        assert!(app_storage_usage_at(temp.path(), "com.rumahl.unknown").is_err());
    }

    #[test]
    fn rejects_a_storage_tree_too_deep_to_measure() {
        let temp = setup();
        let mut path = temp.path().join("com.rumahl.notes");
        for _ in 0..=MAX_USAGE_DEPTH {
            path = path.join("nested");
            std::fs::create_dir(&path).unwrap();
        }
        std::fs::write(path.join("hidden.bin"), vec![0_u8; 4096]).unwrap();
        assert!(app_storage_usage_at(temp.path(), "com.rumahl.notes").is_err());
    }

    #[test]
    fn lists_and_reads_only_inside_the_app_directory() {
        let temp = setup();
        let AppData::Directory(entries) =
            read_app_data_at(temp.path(), "com.rumahl.notes", "").unwrap()
        else {
            panic!("expected a directory");
        };
        assert!(
            entries
                .iter()
                .any(|entry| entry.name == "notes.txt" && !entry.directory && entry.size == 5)
        );
        assert!(
            entries
                .iter()
                .any(|entry| entry.name == "docs" && entry.directory)
        );

        let AppData::File { bytes, .. } =
            read_app_data_at(temp.path(), "com.rumahl.notes", "docs/readme.md").unwrap()
        else {
            panic!("expected a file");
        };
        assert_eq!(bytes, b"# readme");
    }

    #[test]
    fn rejects_traversal_symlinks_and_other_apps() {
        let temp = setup();
        std::fs::write(temp.path().join("secret.txt"), b"secret").unwrap();
        let app = temp.path().join("com.rumahl.notes");
        symlink(temp.path().join("secret.txt"), app.join("escape")).unwrap();
        let _ = symlink("/etc", app.join("etc"));

        assert!(read_app_data_at(temp.path(), "com.rumahl.notes", "../secret.txt").is_err());
        assert!(read_app_data_at(temp.path(), "com.rumahl.notes", "escape").is_err());
        assert!(read_app_data_at(temp.path(), "com.rumahl.notes", "etc/passwd").is_err());
        assert!(read_app_data_at(temp.path(), "com.rumahl.other", "").is_err());
    }
}
