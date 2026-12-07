//! Installation metadata and explicit launch grants come from the platform snapshot.
//! Published web roots are immutable, installation-specific directories.
use rumahl_core::*;
use rumahl_persistence_sqlite::{
    SqliteAccountRoles, SqliteAccountStateRepository, SqliteSnapshotRepository,
};
use rumahl_platform_web::{
    AppAccessError, AppAsset, AppData, AppDataEntry, AppFileAccess, AppFileOutcome, AppGrantInfo,
    AppGrantState, AppProvider, AppRuntimeEnvironment, AppSettingInfo, AppSettingOptionInfo,
    AppStorageInfo, BrowserDelivery, CapabilityOutcome, CapabilityResource, CapabilityResult,
    CatalogApp, ContainerEndpointInfo, GrantIssue, ImportedApp, PackagePreviewResponse,
    PackageUploadFile, RuntimeState, ShellIdentity,
};
use rustix::fs::{Dir, FileType, Mode, OFlags, fstat, open, openat};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
    result.sort_by(|a, b| {
        a.identity()
            .app_id()
            .as_str()
            .cmp(b.identity().app_id().as_str())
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
    /// Per-app storage quota for the private data directory.
    storage_quota: u64,
    /// Persisted manifest setting values; secrets are sealed at rest.
    pub(crate) settings: Option<Arc<rumahl_persistence_sqlite::SqliteAppSettings>>,
    /// Durable network-origin consents.
    pub(crate) network: Option<Arc<rumahl_persistence_sqlite::SqliteNetworkGrants>>,
    /// Session-only network consents, keyed by session and installation.
    pub(crate) network_sessions: NetworkSessions,
    /// Verified package previews that may be installed once. Bound to the
    /// user, session, runtime and exact signed manifest digest.
    previews: Mutex<HashMap<String, PreviewConsent>>,
    /// Publishers revoked through the trust store. Their apps stay visible for
    /// inspection and uninstall but cannot launch or control a runtime.
    revoked_publishers: std::collections::HashSet<String>,
}

struct PreviewConsent {
    user_id: UserId,
    session_id: SessionId,
    manifest_sha256: String,
    runtime: String,
    expires: Instant,
}

/// Session-only network approvals: (session, installation) → [(origin, expiry, allow_private)].
pub(crate) type NetworkSessions = std::sync::Mutex<
    std::collections::HashMap<(SessionId, InstallationId), Vec<(String, Option<u64>, bool)>>,
>;

/// Default per-app storage quota: 256 MiB of private app data.
pub const DEFAULT_APP_STORAGE_QUOTA: u64 = 256 * 1024 * 1024;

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
const MAX_USAGE_INODES: usize = 10_000;
const MAX_USAGE_DEPTH: usize = 16;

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
            roles: None,
            files: None,
            session_grants: crate::app_grants::SessionGrantStore::new(),
            storage_quota: DEFAULT_APP_STORAGE_QUOTA,
            settings: None,
            network: None,
            network_sessions: std::sync::Mutex::new(std::collections::HashMap::new()),
            previews: Mutex::new(HashMap::new()),
            revoked_publishers: std::collections::HashSet::new(),
        })
    }

    /// Applies the publisher revocations from the trusted package store.
    pub fn with_revoked_publishers(mut self, publishers: impl IntoIterator<Item = String>) -> Self {
        self.revoked_publishers = publishers.into_iter().collect();
        self
    }

    fn publisher_is_revoked(&self, app: &InstalledAppSnapshot) -> bool {
        self.revoked_publishers
            .contains(app.identity().publisher_id().as_str())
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

    /// Overrides the per-app storage quota (bytes).
    pub fn with_storage_quota(mut self, quota: u64) -> Self {
        self.storage_quota = quota;
        self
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
    fn runtime_control(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
        allow_revoked: bool,
    ) -> Result<RuntimeController, AppAccessError> {
        let adapters = self.runtime.clone().ok_or(AppAccessError::Unavailable)?;
        let app = self.app(identity, installation)?;
        if !allow_revoked && self.publisher_is_revoked(&app) {
            return Err(AppAccessError::Denied);
        }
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
        if accounts
            .accounts()
            .get(&identity.user_id)
            .is_some_and(|a| a.can_authenticate())
            && accounts
                .sessions()
                .get(&identity.session_id)
                .is_some_and(|s| s.user_id() == &identity.user_id && s.is_active_at(now))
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
        let used = app_storage_usage_at(root, app_id)?;
        Ok(AppStorageInfo {
            used_bytes: used,
            quota_bytes: self.storage_quota,
        })
    }
}

/// Measures the bytes below one app's data directory without following
/// symlinks. The walk is bounded; a tree larger than the bound reports at
/// least what was seen rather than stalling the request.
pub(crate) fn app_storage_usage_at(root: &Path, app_id: &str) -> Result<u64, AppAccessError> {
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::DIRECTORY;
    let root_fd = open(root, flags, Mode::empty()).map_err(|_| AppAccessError::Denied)?;
    let directory =
        openat(&root_fd, app_id, flags, Mode::empty()).map_err(|_| AppAccessError::Denied)?;
    let mut total = 0_u64;
    let mut seen = 0_usize;
    fn walk(fd: &rustix::fd::OwnedFd, depth: usize, total: &mut u64, seen: &mut usize) {
        if depth > MAX_USAGE_DEPTH || *seen > MAX_USAGE_INODES {
            return;
        }
        let Ok(entries) = Dir::read_from(fd) else {
            return;
        };
        for entry in entries {
            let Ok(entry) = entry else { continue };
            if *seen > MAX_USAGE_INODES {
                return;
            }
            *seen += 1;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == "." || name == ".." {
                continue;
            }
            match entry.file_type() {
                FileType::Directory => {
                    if let Ok(child) = openat(
                        fd,
                        name.as_str(),
                        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::DIRECTORY,
                        Mode::empty(),
                    ) {
                        walk(&child, depth + 1, total, seen);
                    }
                }
                FileType::RegularFile => {
                    let child = openat(
                        fd,
                        name.as_str(),
                        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
                        Mode::empty(),
                    );
                    let Ok(child) = child else { continue };
                    let Ok(stat) = fstat(&child) else { continue };
                    if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile {
                        *total =
                            total.saturating_add(u64::try_from(stat.st_size.max(0)).unwrap_or(0));
                    }
                }
                _ => {}
            }
        }
    }
    walk(&directory, 0, &mut total, &mut seen);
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
    fn catalog_from(&self, apps: Vec<InstalledAppSnapshot>) -> Vec<CatalogApp> {
        apps.iter()
            .map(|app| {
                let revoked = self.publisher_is_revoked(app);
                CatalogApp {
                    id: app.identity().app_id().as_str().into(),
                    installation_id: *app.installation_id(),
                    title: app.manifest().display_name().into(),
                    version: app.manifest().version().to_string(),
                    launchable: !revoked
                        && match app.manifest().runtime().kind() {
                            RuntimeKind::Web => Self::web_entry(app).is_some_and(|path| {
                                self.read_asset(*app.installation_id(), path, false).is_ok()
                            }),
                            RuntimeKind::Container => {
                                self.runtime.is_some()
                                    && app.manifest().runtime().container_http_endpoint().is_some()
                            }
                            RuntimeKind::Native => false,
                        },
                    revoked,
                    capabilities: app_capabilities(app),
                    runtime: match app.manifest().runtime().kind() {
                        RuntimeKind::Web => "web",
                        RuntimeKind::Container => "container",
                        RuntimeKind::Native => "native",
                    }
                    .into(),
                    lifecycle: app.manifest().lifecycle().as_str().into(),
                    connectors: app
                        .manifest()
                        .connectors()
                        .iter()
                        .map(|connector| connector.target().as_str().to_owned())
                        .collect(),
                }
            })
            .collect()
    }
    fn import_owned(
        &self,
        identity: ShellIdentity,
        files: Vec<PackageUploadFile>,
        consent: Option<&str>,
        allow_unsigned: bool,
        share_services: bool,
    ) -> Result<ImportedApp, AppAccessError> {
        let state_dir = self.root.parent().ok_or(AppAccessError::Unavailable)?;
        let staging = state_dir.join("import-staging").join(format!(
            "consent-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0)
        ));
        let result = (|| {
            write_staging(&staging, &files)?;
            // Re-verify the exact bytes and bind them to the preview the user
            // saw. The import then verifies the signature again.
            let preview = crate::install::preview_package_dir(&staging).map_err(preview_error)?;
            if !preview.installable {
                return Err(AppAccessError::Denied);
            }
            if !preview.signed && !allow_unsigned {
                return Err(AppAccessError::ConsentRequired);
            }
            if preview.runtime != "web" {
                let token = consent.ok_or(AppAccessError::ConsentRequired)?;
                let mut previews = self
                    .previews
                    .lock()
                    .map_err(|_| AppAccessError::Unavailable)?;
                let entry = previews
                    .remove(token)
                    .ok_or(AppAccessError::ConsentRequired)?;
                if !consent_matches(&entry, identity, &preview.manifest_sha256, &preview.runtime) {
                    return Err(AppAccessError::ConsentRequired);
                }
            }
            crate::install::install_package_dir_with_options(
                state_dir,
                &staging,
                allow_unsigned,
                share_services,
            )
            .map_err(|error| install_error_access(state_dir, error))
        })();
        let _ = std::fs::remove_dir_all(&staging);
        let info = result?;
        Ok(ImportedApp {
            id: info.app_id,
            installation_id: info.installation_id,
            title: info.title,
            version: info.version,
        })
    }
}

impl AppProvider for PersistentApps {
    fn catalog(&self, identity: ShellIdentity) -> Result<Vec<CatalogApp>, AppAccessError> {
        let apps = self.apps(identity)?;
        Ok(self.catalog_from(apps))
    }
    fn system_catalog(&self, user: UserId) -> Result<Vec<CatalogApp>, AppAccessError> {
        // Background update checks need no browser session, but the account
        // must still be active and the apps are filtered by its grants.
        let accounts = self
            .accounts
            .load()
            .map_err(|_| AppAccessError::Unavailable)?;
        if !accounts
            .accounts()
            .get(&user)
            .is_some_and(|account| account.can_authenticate())
        {
            return Err(AppAccessError::Denied);
        }
        let Some(snapshot) = self
            .platform
            .load()
            .map_err(|_| AppAccessError::Unavailable)?
        else {
            return Ok(Vec::new());
        };
        let identity = ShellIdentity {
            user_id: user,
            session_id: SessionId::new(),
        };
        Ok(self.catalog_from(authorized_apps(&snapshot, identity)?))
    }
    fn system_import_update(
        &self,
        user: UserId,
        files: Vec<PackageUploadFile>,
        expected_id: &str,
    ) -> Result<ImportedApp, AppAccessError> {
        let accounts = self
            .accounts
            .load()
            .map_err(|_| AppAccessError::Unavailable)?;
        if !accounts
            .accounts()
            .get(&user)
            .is_some_and(|account| account.can_authenticate())
        {
            return Err(AppAccessError::Denied);
        }
        // Sessionless installs are updates only: the app must already be
        // installed for this account.
        let Some(snapshot) = self
            .platform
            .load()
            .map_err(|_| AppAccessError::Unavailable)?
        else {
            return Err(AppAccessError::Denied);
        };
        let identity = ShellIdentity {
            user_id: user,
            session_id: SessionId::new(),
        };
        let installed = authorized_apps(&snapshot, identity)?;
        if !installed
            .iter()
            .any(|app| app.identity().app_id().as_str() == expected_id)
        {
            return Err(AppAccessError::Denied);
        }
        // Verify the exact bytes first: the signed manifest must describe the
        // same app and stay web-only (no consent is possible without a user).
        let state_dir = self.root.parent().ok_or(AppAccessError::Unavailable)?;
        let staging = state_dir.join("import-staging").join(format!(
            "system-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0)
        ));
        let preview = write_staging(&staging, &files)
            .and_then(|()| crate::install::preview_package_dir(&staging).map_err(preview_error));
        let _ = std::fs::remove_dir_all(&staging);
        let preview = preview?;
        if !preview.installable || preview.runtime != "web" || preview.app_id != expected_id {
            return Err(AppAccessError::ConsentRequired);
        }
        self.import_owned(identity, files, None, false, true)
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
        Ok(app
            .manifest()
            .settings()
            .iter()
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
            })
            .collect())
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
            self.runtime_control(identity, installation, true)?
                .status(&installation),
        )
    }
    fn start_runtime(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<RuntimeState, AppAccessError> {
        runtime_state(
            self.runtime_control(identity, installation, false)?
                .start(&installation),
        )
    }
    fn stop_runtime(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<RuntimeState, AppAccessError> {
        // Stopping a revoked app is always allowed: revocation must never
        // trap a running process that the user cannot shut down.
        runtime_state(
            self.runtime_control(identity, installation, true)?
                .stop(&installation),
        )
    }
    fn uninstall_app(
        &self,
        identity: ShellIdentity,
        installation: InstallationId,
    ) -> Result<(), AppAccessError> {
        self.app(identity, installation)?;
        let state_dir = self.root.parent().ok_or(AppAccessError::Unavailable)?;
        crate::install::uninstall_package_dir(state_dir, &installation)
            .map_err(|_| AppAccessError::Unavailable)?;
        self.clear_app_configuration(&installation);
        Ok(())
    }
    fn preview_package(
        &self,
        identity: ShellIdentity,
        files: Vec<PackageUploadFile>,
    ) -> Result<PackagePreviewResponse, AppAccessError> {
        self.authenticate(identity)?;
        let state_dir = self.root.parent().ok_or(AppAccessError::Unavailable)?;
        let staging = state_dir.join("import-staging").join(format!(
            "preview-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0)
        ));
        let result = write_staging(&staging, &files)
            .and_then(|()| crate::install::preview_package_dir(&staging).map_err(preview_error));
        let _ = std::fs::remove_dir_all(&staging);
        let mut preview = result?;
        if preview.installable && preview.runtime == "native" {
            // Preview reflects the same default-deny policy the importer
            // enforces, so the Store cannot offer a package that is certain to
            // fail after consent.
            let engine =
                crate::policy_engine::LocalPolicyEngine::open(&state_dir.join("accounts.sqlite"))
                    .map_err(|_| AppAccessError::Unavailable)?;
            if !rumahl_platform_web::PolicyEngine::native_enabled(&engine) {
                preview.installable = false;
                preview.validation_error =
                    Some("native execution is disabled by the device policy".to_owned());
                preview.warnings.push("native-trust-disabled".to_owned());
            } else if !rumahl_platform_web::PolicyEngine::native_publishers(&engine)
                .iter()
                .any(|publisher| publisher == &preview.publisher_id)
            {
                preview.installable = false;
                preview.validation_error = Some(
                    "the native publisher allowlist does not include this publisher".to_owned(),
                );
                preview
                    .warnings
                    .push("native-publisher-not-allowed".to_owned());
            }
        }
        // Only a non-web package needs a one-time consent token. Web installs
        // keep their existing flow; native/container installs never bypass it.
        let token = if preview.installable && preview.runtime != "web" {
            let token = rumahl_account_auth::SessionToken::generate()
                .map_err(|_| AppAccessError::Unavailable)?
                .encode()
                .to_string();
            let now = Instant::now();
            let mut previews = self
                .previews
                .lock()
                .map_err(|_| AppAccessError::Unavailable)?;
            previews.retain(|_, consent| consent.expires > now);
            if previews.len() >= 128 {
                return Err(AppAccessError::Unavailable);
            }
            previews.insert(
                token.clone(),
                PreviewConsent {
                    user_id: identity.user_id,
                    session_id: identity.session_id,
                    manifest_sha256: preview.manifest_sha256.clone(),
                    runtime: preview.runtime.clone(),
                    expires: now + Duration::from_secs(300),
                },
            );
            token
        } else {
            String::new()
        };
        Ok(PackagePreviewResponse {
            preview_version: 1,
            preview,
            token,
        })
    }
    fn import_package_consented(
        &self,
        identity: ShellIdentity,
        files: Vec<PackageUploadFile>,
        consent: Option<&str>,
        allow_unsigned: bool,
    ) -> Result<ImportedApp, AppAccessError> {
        self.import_package_consented_with_options(identity, files, consent, allow_unsigned, true)
    }
    fn import_package_consented_with_options(
        &self,
        identity: ShellIdentity,
        files: Vec<PackageUploadFile>,
        consent: Option<&str>,
        allow_unsigned: bool,
        share_services: bool,
    ) -> Result<ImportedApp, AppAccessError> {
        self.authenticate(identity)?;
        self.import_owned(identity, files, consent, allow_unsigned, share_services)
    }
    fn import_package(
        &self,
        identity: ShellIdentity,
        files: Vec<PackageUploadFile>,
    ) -> Result<ImportedApp, AppAccessError> {
        // The unchecked entry point must not be able to bypass the preview
        // consent for container/native packages. Web installs still work.
        self.import_package_consented(identity, files, None, false)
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
    fn session_ended(&self, session: rumahl_core::SessionId) {
        self.end_session(session);
        self.end_network_session(session);
    }
}

/// Writes uploaded package files into a fresh owner-only staging directory.
fn consent_matches(
    entry: &PreviewConsent,
    identity: ShellIdentity,
    manifest_sha256: &str,
    runtime: &str,
) -> bool {
    entry.user_id == identity.user_id
        && entry.session_id == identity.session_id
        && entry.expires > Instant::now()
        && entry.manifest_sha256 == manifest_sha256
        && entry.runtime == runtime
}

fn preview_error(error: crate::install::InstallError) -> AppAccessError {
    match error {
        crate::install::InstallError::Import(
            rumahl_platform_buildroot::PackageImportError::Verification(_)
            | rumahl_platform_buildroot::PackageImportError::Manifest(_),
        ) => AppAccessError::Denied,
        _ => AppAccessError::Unavailable,
    }
}

fn install_error_access(state_dir: &Path, error: crate::install::InstallError) -> AppAccessError {
    let _ = std::fs::write(state_dir.join("last-import-error"), format!("{error:?}"));
    if matches!(
        error,
        crate::install::InstallError::Import(
            rumahl_platform_buildroot::PackageImportError::PublisherNotAllowed
        )
    ) {
        AppAccessError::Denied
    } else {
        AppAccessError::Unavailable
    }
}

fn write_staging(dir: &Path, files: &[PackageUploadFile]) -> Result<(), AppAccessError> {
    let fail = |error: std::io::Error| {
        if let Some(state_dir) = dir.parent().and_then(Path::parent) {
            let _ = std::fs::write(state_dir.join("last-import-error"), error.to_string());
        }
        AppAccessError::Unavailable
    };
    std::fs::create_dir_all(dir).map_err(fail)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(fail)?;
    for file in files {
        let target = dir.join(&file.path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(fail)?;
        }
        std::fs::write(&target, &file.bytes).map_err(fail)?;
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
        Err(_) => Err(AppAccessError::Unavailable),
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
    fn preview_consent_is_bound_to_user_session_digest_and_runtime() {
        let identity = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let consent = PreviewConsent {
            user_id: identity.user_id,
            session_id: identity.session_id,
            manifest_sha256: "a".repeat(64),
            runtime: "container".to_owned(),
            expires: Instant::now() + Duration::from_secs(60),
        };
        assert!(consent_matches(
            &consent,
            identity,
            &"a".repeat(64),
            "container"
        ));
        assert!(!consent_matches(
            &consent,
            ShellIdentity {
                session_id: SessionId::new(),
                ..identity
            },
            &"a".repeat(64),
            "container"
        ));
        assert!(!consent_matches(
            &consent,
            identity,
            &"b".repeat(64),
            "container"
        ));
        assert!(!consent_matches(&consent, identity, &"a".repeat(64), "web"));
        let expired = PreviewConsent {
            expires: Instant::now() - Duration::from_secs(1),
            ..consent
        };
        assert!(!consent_matches(
            &expired,
            identity,
            &"a".repeat(64),
            "container"
        ));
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
