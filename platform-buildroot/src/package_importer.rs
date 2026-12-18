use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rumahl_app_operations::{AppOperationRunner, AppOperationRunnerError, RuntimeSecretDelivery};
use rumahl_app_packages::{
    DistributionKind, NativeArtifactPublishError, NativeArtifactPublisher,
    NativeArtifactPublisherConfig, NativeArtifactPublisherConfigError, PackageVerificationError,
    PackageVerifier, PublishedAssets, TrustStore, TrustStoreError, VerifiedPackage,
    WebAssetPublishError, WebAssetPublisher, WebAssetPublisherConfig, WebAssetPublisherConfigError,
};

use crate::{UpstreamInstallError, UpstreamInstaller, UpstreamInstallerConfig};
use rumahl_core::{
    AppDatabaseProvider, AppId, AppOperation, AppOperationKind, AppOperationRepository,
    AppRuntimeProvider, InMemoryGrantStore, InstallationId, PackagePath,
    PlatformSnapshotRepository, PlatformState, RuntimeEntrypointTarget, RuntimeKind, SecretStore,
};
use rumahl_oidc_provider::{InstalledAppOriginResolver, OidcClientRepository};

use crate::{ContainerImageImporter, DockerImageReference, StagedImage, StagedImageEnvironment};

#[derive(Debug, Clone)]
pub struct PackageImporterConfig {
    trust_store: PathBuf,
    system_trust_store: Option<PathBuf>,
    assets: WebAssetPublisherConfig,
    native_root: Option<PathBuf>,
    upstream: Option<UpstreamInstallerConfig>,
    allow_unsigned: bool,
}

#[derive(Debug)]
pub enum PackageImporterConfigError {
    TrustStoreRead(io::Error),
    TrustStore(TrustStoreError),
    SystemTrustStoreRead(io::Error),
    SystemTrustStore(TrustStoreError),
    AssetRoot(WebAssetPublisherConfigError),
    NativeRoot(NativeArtifactPublisherConfigError),
}

/// Coordinates verification with publication for one package.
pub struct PackageImporter<I> {
    verifier: PackageVerifier,
    assets: WebAssetPublisher,
    native: Option<NativeArtifactPublisher>,
    upstream: Option<UpstreamInstaller>,
    image_importer: I,
}

/// What a publish call produced, depending on the declared runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublishedInstall {
    Web(PublishedAssets),
    Container {
        /// Number of declared container artifacts.
        images: usize,
        /// The immutable image reference the runtime resolves for this app.
        image: DockerImageReference,
        /// The image's own configuration environment, captured at import.
        environment: Vec<StagedImageEnvironment>,
    },
    Native {
        artifacts: usize,
    },
    Upstream {
        app: PathBuf,
    },
}

/// A package that was verified, published and (if needed) recovered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPackage {
    installation_id: InstallationId,
    published: PublishedInstall,
}

#[derive(Debug)]
pub enum PackageImportError {
    Verification(PackageVerificationError),
    Manifest(rumahl_app_packages::PackageManifestError),
    Publisher(WebAssetPublishError),
    NativePublisher(NativeArtifactPublishError),
    Upstream(UpstreamInstallError),
    ImageImport(Box<dyn Error + Send + Sync + 'static>),
    Journal(Box<dyn Error + Send + Sync + 'static>),
    Install(Box<AppOperationRunnerError>),
    UnsupportedRuntime(RuntimeKind),
    UnsupportedUpdateRuntime(RuntimeKind),
    UpstreamDistributionPending(DistributionKind),
    AlreadyInstalled(AppId),
    UpdateRolledBack(String),
    MissingWebEntrypoint,
    MissingContainerArtifact,
    /// The publisher allowlist policy does not include this package's
    /// publisher.
    PublisherNotAllowed,
}

impl PackageImporterConfig {
    pub fn new(
        trust_store: impl Into<PathBuf>,
        asset_root: impl Into<PathBuf>,
    ) -> Result<Self, PackageImporterConfigError> {
        let assets = WebAssetPublisherConfig::new(asset_root)
            .map_err(PackageImporterConfigError::AssetRoot)?;
        Ok(Self {
            trust_store: trust_store.into(),
            system_trust_store: None,
            assets,
            native_root: None,
            upstream: None,
            allow_unsigned: false,
        })
    }

    /// Allows an unsigned non-system package after explicit user consent.
    pub fn with_allow_unsigned(mut self, allow: bool) -> Self {
        self.allow_unsigned = allow;
        self
    }

    /// Enables signed system apps and services with a separate trust store.
    /// Without it, every system package fails closed.
    pub fn with_system_trust_store(mut self, path: impl Into<PathBuf>) -> Self {
        self.system_trust_store = Some(path.into());
        self
    }

    /// Enables publication of verified native artifacts for system apps.
    pub fn with_native_root(
        mut self,
        path: impl Into<PathBuf>,
    ) -> Result<Self, PackageImporterConfigError> {
        let path = path.into();
        NativeArtifactPublisherConfig::new(path.clone())
            .map_err(PackageImporterConfigError::NativeRoot)?;
        self.native_root = Some(path);
        Ok(self)
    }

    /// Enables the vendor rootfs path for signed `upstream` distributions.
    /// `root` is the stream supervisor's state root; the installer writes
    /// `<root>/<installation>/app`.
    pub fn with_upstream_root(
        mut self,
        root: impl Into<PathBuf>,
        helper: impl Into<PathBuf>,
    ) -> Self {
        self.upstream = Some(UpstreamInstallerConfig::new(root, helper));
        self
    }
}

impl<I> PackageImporter<I> {
    pub fn new(
        config: PackageImporterConfig,
        image_importer: I,
    ) -> Result<Self, PackageImporterConfigError> {
        let bytes =
            fs::read(&config.trust_store).map_err(PackageImporterConfigError::TrustStoreRead)?;
        let trust_store =
            TrustStore::from_bytes(&bytes).map_err(PackageImporterConfigError::TrustStore)?;
        let mut verifier =
            PackageVerifier::new(trust_store).with_allow_unsigned(config.allow_unsigned);
        if let Some(path) = &config.system_trust_store {
            match fs::read(path) {
                Ok(bytes) => {
                    let system_trust_store = TrustStore::from_bytes(&bytes)
                        .map_err(PackageImporterConfigError::SystemTrustStore)?;
                    verifier = verifier.with_system_store(system_trust_store);
                }
                // A missing system store only rejects system packages; it must
                // not disable ordinary app installs on a development device.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(PackageImporterConfigError::SystemTrustStoreRead(error));
                }
            }
        }

        let native = config
            .native_root
            .map(NativeArtifactPublisherConfig::new)
            .transpose()
            .map_err(PackageImporterConfigError::NativeRoot)?
            .map(NativeArtifactPublisher::new);

        Ok(Self {
            verifier,
            assets: WebAssetPublisher::new(config.assets),
            native,
            upstream: config.upstream.map(UpstreamInstaller::new),
            image_importer,
        })
    }

    pub fn verify(&self, package_root: &Path) -> Result<VerifiedPackage, PackageImportError> {
        self.verifier
            .verify(package_root)
            .map_err(PackageImportError::Verification)
    }
}

impl<I: ContainerImageImporter> PackageImporter<I> {
    /// Publishes a verified package for the given installation.
    ///
    /// Web runtimes publish their asset tree; container runtimes import the
    /// declared artifact and record the immutable image reference. Native
    /// runtimes have no import path yet and fail closed.
    pub fn publish(
        &self,
        installation_id: &InstallationId,
        package_root: &Path,
        package: &VerifiedPackage,
    ) -> Result<PublishedInstall, PackageImportError> {
        if let Some(distribution) = package.manifest().app().distribution() {
            match distribution.kind() {
                DistributionKind::Bundled => {}
                DistributionKind::Upstream => {
                    let installer = self.upstream.as_ref().ok_or(
                        PackageImportError::UpstreamDistributionPending(DistributionKind::Upstream),
                    )?;
                    let app = installer
                        .install(installation_id, distribution)
                        .map_err(PackageImportError::Upstream)?;
                    return Ok(PublishedInstall::Upstream { app });
                }
                DistributionKind::External => {
                    return Err(PackageImportError::UpstreamDistributionPending(
                        DistributionKind::External,
                    ));
                }
            }
        }
        match package.manifest().app().runtime().kind() {
            RuntimeKind::Web => {
                require_web_entrypoints(package)?;
                let published = self
                    .assets
                    .publish(installation_id, package_root, package)
                    .map_err(PackageImportError::Publisher)?;
                Ok(PublishedInstall::Web(published))
            }
            RuntimeKind::Upstream => Err(PackageImportError::UpstreamDistributionPending(
                DistributionKind::Upstream,
            )),
            RuntimeKind::Container => {
                let runtime = package.manifest().app().runtime();
                if runtime.has_services() {
                    let mut first: Option<DockerImageReference> = None;
                    for service in runtime.services() {
                        let image = DockerImageReference::parse(service.image().as_str())
                            .map_err(|error| PackageImportError::ImageImport(Box::new(error)))?;
                        if first.is_none() {
                            first = Some(image);
                        }
                    }
                    let image = first.ok_or(PackageImportError::MissingContainerArtifact)?;
                    return Ok(PublishedInstall::Container {
                        images: runtime.services().len(),
                        image,
                        environment: Vec::new(),
                    });
                }
                let artifacts = container_artifacts(package)?;
                let mut staged: Option<StagedImage> = None;
                for artifact in &artifacts {
                    let image = self
                        .image_importer
                        .stage_image(installation_id, package_root, artifact)
                        .map_err(|error| PackageImportError::ImageImport(Box::new(error)))?;
                    // A container app runs exactly one image; the runtime
                    // spec refuses more. Report the staged image the runtime
                    // would resolve to, keeping the artifact count for
                    // diagnostics.
                    staged = Some(image);
                }
                let staged = staged.expect("container artifacts are non-empty");
                Ok(PublishedInstall::Container {
                    images: artifacts.len(),
                    image: staged.reference().clone(),
                    environment: staged.environment().to_vec(),
                })
            }
            RuntimeKind::Native => {
                if package.manifest().app().system().is_none() {
                    return Err(PackageImportError::UnsupportedRuntime(RuntimeKind::Native));
                }
                let publisher = self
                    .native
                    .as_ref()
                    .ok_or(PackageImportError::UnsupportedRuntime(RuntimeKind::Native))?;
                let published = publisher
                    .publish(installation_id, package_root, package)
                    .map_err(PackageImportError::NativePublisher)?;
                Ok(PublishedInstall::Native {
                    artifacts: published.file_count(),
                })
            }
        }
    }

    /// Replaces the published payload of an existing installation.
    fn replace_payload(
        &self,
        installation_id: &InstallationId,
        package_root: &Path,
        package: &VerifiedPackage,
    ) -> Result<PublishedInstall, PackageImportError> {
        if let Some(distribution) = package.manifest().app().distribution() {
            match distribution.kind() {
                DistributionKind::Bundled => {}
                DistributionKind::Upstream => {
                    return self.publish(installation_id, package_root, package);
                }
                DistributionKind::External => {
                    return Err(PackageImportError::UpstreamDistributionPending(
                        DistributionKind::External,
                    ));
                }
            }
        }
        match package.manifest().app().runtime().kind() {
            RuntimeKind::Web => {
                require_web_entrypoints(package)?;
                self.assets
                    .replace(installation_id, package_root, package)
                    .map(PublishedInstall::Web)
                    .map_err(PackageImportError::Publisher)
            }
            RuntimeKind::Container => self.publish(installation_id, package_root, package),
            RuntimeKind::Upstream => self.publish(installation_id, package_root, package),
            kind => Err(PackageImportError::UnsupportedUpdateRuntime(kind)),
        }
    }

    /// Verifies a package, installs or updates it through the runner and
    /// publishes the package payload.
    ///
    /// An app id that is already installed is updated in place (newer version
    /// required), keeping its installation identity, grants and data. A
    /// container installation or update normally fails its first runtime step
    /// because the new image reference does not exist yet. When the runner
    /// reports an error, the matching incomplete operation is located, the
    /// package is published for its installation id, and startup recovery
    /// resumes the operation forward. A web package can commit directly and is
    /// published afterwards.
    pub fn install<J, D, U, R, O, P, S, T>(
        &self,
        runner: &AppOperationRunner<J, D, U, R, O, P, S, T>,
        package_root: &Path,
        state: &mut PlatformState,
        grants: &mut InMemoryGrantStore,
        allowed_publishers: &[String],
    ) -> Result<InstalledPackage, PackageImportError>
    where
        J: AppOperationRepository,
        D: AppDatabaseProvider,
        U: AppRuntimeProvider,
        R: OidcClientRepository,
        O: InstalledAppOriginResolver,
        P: PlatformSnapshotRepository,
        S: SecretStore,
        T: RuntimeSecretDelivery,
    {
        let verified = self.verify(package_root)?;
        let manifest = verified
            .to_app_manifest()
            .map_err(PackageImportError::Manifest)?;
        // The publisher allowlist is an install policy, not a trust decision:
        // the signature must verify against the trust store either way, and an
        // empty allowlist means every trusted publisher.
        if !allowed_publishers.is_empty()
            && !allowed_publishers
                .iter()
                .any(|publisher| publisher == manifest.publisher_id().as_str())
        {
            return Err(PackageImportError::PublisherNotAllowed);
        }
        let app_id = verified.manifest().app().app_id().clone();
        let existing = state.installed_apps().get_by_app_id(&app_id).cloned();
        cleanup_stale_install_operations(
            runner,
            &app_id,
            existing.as_ref().map(|app| *app.installation_id()),
            state,
            grants,
        )?;
        if existing
            .as_ref()
            .is_some_and(|app| app.manifest().version() == manifest.version())
        {
            return Err(PackageImportError::AlreadyInstalled(app_id));
        }
        let update_from = existing.map(|app| *app.installation_id());
        let before_operations: std::collections::HashSet<String> = runner
            .journal()
            .list_incomplete()
            .map_err(|journal| PackageImportError::Journal(Box::new(journal)))?
            .into_iter()
            .map(|operation| operation.id().to_string())
            .collect();

        // An existing installation is updated in place; the lifecycle rejects
        // versions that do not move forward.
        let started = match update_from {
            Some(installation_id) => runner
                .update(&installation_id, manifest, state, grants)
                .map(|result| (*result.app().installation_id(), AppOperationKind::Update)),
            None => runner
                .install(manifest, state, grants)
                .map(|result| (*result.app().installation_id(), AppOperationKind::Install)),
        };

        match started {
            Ok((installation_id, _kind)) => {
                let published = self.publish(&installation_id, package_root, &verified)?;
                Ok(InstalledPackage {
                    installation_id,
                    published,
                })
            }
            Err(error) => {
                let operations = runner
                    .journal()
                    .list_incomplete()
                    .map_err(|journal| PackageImportError::Journal(Box::new(journal)))?;
                let Some(operation) = select_new_incomplete_operation(
                    operations,
                    &app_id,
                    &before_operations,
                ) else {
                    return Err(PackageImportError::Install(Box::new(error)));
                };
                let operation_id = *operation.id();
                let installation_id = *operation.installation_id();
                let published = self.publish(&installation_id, package_root, &verified)?;
                runner
                    .recover_operation(&operation_id, state, grants)
                    .map_err(|error| PackageImportError::Install(Box::new(error)))?;
                Ok(InstalledPackage {
                    installation_id,
                    published,
                })
            }
        }
    }

    /// Installs a package, or replaces an existing installation with the
    /// verified package's newer version. Container and native updates remain
    /// closed until their staged artifacts are versioned; static web apps can
    /// be replaced safely because their assets are installation-scoped.
    pub fn install_or_update<J, D, U, R, O, P, S, T>(
        &self,
        runner: &AppOperationRunner<J, D, U, R, O, P, S, T>,
        package_root: &Path,
        state: &mut PlatformState,
        grants: &mut InMemoryGrantStore,
    ) -> Result<InstalledPackage, PackageImportError>
    where
        J: AppOperationRepository,
        D: AppDatabaseProvider,
        U: AppRuntimeProvider,
        R: OidcClientRepository,
        O: InstalledAppOriginResolver,
        P: PlatformSnapshotRepository,
        S: SecretStore,
        T: RuntimeSecretDelivery,
    {
        let verified = self.verify(package_root)?;
        let manifest = verified
            .to_app_manifest()
            .map_err(PackageImportError::Manifest)?;
        let app_id = verified.manifest().app().app_id().clone();

        let Some(existing) = state.installed_apps().get_by_app_id(&app_id).cloned() else {
            return self.install(runner, package_root, state, grants, &[]);
        };
        let installation_id = *existing.installation_id();

        if existing.manifest().version() == manifest.version() {
            return Err(PackageImportError::AlreadyInstalled(app_id));
        }
        // System components are kept side by side in the versions the user
        // installed; dependents resolve the provider that satisfies their
        // minimum version. Regular apps keep the update-in-place model.
        if existing.manifest().is_system() && manifest.is_system() {
            return self.install(runner, package_root, state, grants, &[]);
        }
        if manifest.runtime().kind() == RuntimeKind::Native {
            return Err(PackageImportError::UnsupportedUpdateRuntime(
                RuntimeKind::Native,
            ));
        }

        let before_operations: std::collections::HashSet<String> = runner
            .journal()
            .list_incomplete()
            .map_err(|journal| PackageImportError::Journal(Box::new(journal)))?
            .into_iter()
            .map(|operation| operation.id().to_string())
            .collect();
        match runner.update(&installation_id, manifest, state, grants) {
            Ok(_) => {
                let published = self.replace_payload(&installation_id, package_root, &verified)?;
                Ok(InstalledPackage {
                    installation_id,
                    published,
                })
            }
            Err(error) => {
                let operations = runner
                    .journal()
                    .list_incomplete()
                    .map_err(|journal| PackageImportError::Journal(Box::new(journal)))?;
                let Some(operation) = select_new_incomplete_operation(
                    operations,
                    &app_id,
                    &before_operations,
                ) else {
                    return Err(PackageImportError::Install(Box::new(error)));
                };
                let operation_id = *operation.id();
                let installation_id = *operation.installation_id();
                let published = self.replace_payload(&installation_id, package_root, &verified)?;
                let report = runner
                    .recover_operation(&operation_id, state, grants)
                    .map_err(|error| PackageImportError::Install(Box::new(error)))?;
                if report.committed() == 0 && report.compensated() > 0 {
                    return Err(PackageImportError::UpdateRolledBack(
                        app_id.as_str().to_owned(),
                    ));
                }
                Ok(InstalledPackage {
                    installation_id,
                    published,
                })
            }
        }
    }
}

/// Compensates stale incomplete install operations left by older failed
/// attempts for the same app id before starting a new install/update. Their
/// resources are keyed by their own installation id, so cleaning them never
/// touches a currently installed copy of the app.
fn cleanup_stale_install_operations<J, D, U, R, O, P, S, T>(
    runner: &AppOperationRunner<J, D, U, R, O, P, S, T>,
    app_id: &AppId,
    current_installation: Option<InstallationId>,
    state: &mut PlatformState,
    grants: &mut InMemoryGrantStore,
) -> Result<(), PackageImportError>
where
    J: AppOperationRepository,
    D: AppDatabaseProvider,
    U: AppRuntimeProvider,
    R: OidcClientRepository,
    O: InstalledAppOriginResolver,
    P: PlatformSnapshotRepository,
    S: SecretStore,
    T: RuntimeSecretDelivery,
{
    let operations = runner
        .journal()
        .list_incomplete()
        .map_err(|journal| PackageImportError::Journal(Box::new(journal)))?;
    for operation in operations {
        if operation.kind() != AppOperationKind::Install {
            continue;
        }
        let Some(target) = operation.target_app() else {
            continue;
        };
        if target.identity().app_id() != app_id {
            continue;
        }
        if current_installation == Some(*operation.installation_id()) {
            continue;
        }
        runner
            .compensate_install(operation.id(), state, grants)
            .map_err(|error| PackageImportError::Install(Box::new(error)))?;
    }
    Ok(())
}

/// Only the operation created by the current call may be recovered. Older
/// incomplete entries belong to previous attempts and must not be replayed
/// against the current state (that could resurrect a stale installation id
/// and report "app is already installed" for a different installation).
fn select_new_incomplete_operation(
    operations: Vec<AppOperation>,
    app_id: &AppId,
    before: &std::collections::HashSet<String>,
) -> Option<AppOperation> {
    operations.into_iter().find(|operation| {
        !before.contains(&operation.id().to_string())
            && matches!(
                operation.kind(),
                AppOperationKind::Install | AppOperationKind::Update
            )
            && operation
                .target_app()
                .map(|target| target.identity().app_id() == app_id)
                .unwrap_or(false)
    })
}

impl InstalledPackage {
    pub fn installation_id(&self) -> &InstallationId {
        &self.installation_id
    }

    pub fn published(&self) -> &PublishedInstall {
        &self.published
    }

    pub fn into_parts(self) -> (InstallationId, PublishedInstall) {
        (self.installation_id, self.published)
    }
}

fn require_web_entrypoints(package: &VerifiedPackage) -> Result<(), PackageImportError> {
    let entrypoints = package
        .manifest()
        .app()
        .runtime()
        .entrypoints()
        .iter()
        .filter_map(|entrypoint| entrypoint.target().package_path());

    let mut found = false;
    for path in entrypoints {
        found = true;
        let listed = package.files().iter().any(|file| file.path() == path);
        if !listed {
            return Err(PackageImportError::Verification(
                PackageVerificationError::MissingFile(path.to_string()),
            ));
        }
    }

    if found {
        Ok(())
    } else {
        Err(PackageImportError::MissingWebEntrypoint)
    }
}

#[cfg(test)]
fn published_container_environment(published: &PublishedInstall) -> &[StagedImageEnvironment] {
    match published {
        PublishedInstall::Container { environment, .. } => environment,
        PublishedInstall::Web(_)
        | PublishedInstall::Native { .. }
        | PublishedInstall::Upstream { .. } => &[],
    }
}

fn container_artifacts(package: &VerifiedPackage) -> Result<Vec<&PackagePath>, PackageImportError> {
    let artifacts = package
        .manifest()
        .app()
        .runtime()
        .entrypoints()
        .iter()
        .filter_map(|entrypoint| match entrypoint.target() {
            RuntimeEntrypointTarget::ContainerArtifact(path) => Some(path),
            _ => None,
        })
        .collect::<Vec<_>>();

    if artifacts.is_empty() {
        Err(PackageImportError::MissingContainerArtifact)
    } else {
        Ok(artifacts)
    }
}

impl fmt::Display for PackageImporterConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TrustStoreRead(error) => {
                write!(f, "package trust store could not be read: {error}")
            }
            Self::TrustStore(error) => write!(f, "package trust store is invalid: {error}"),
            Self::SystemTrustStoreRead(error) => {
                write!(f, "system trust store could not be read: {error}")
            }
            Self::SystemTrustStore(error) => {
                write!(f, "system trust store is invalid: {error}")
            }
            Self::AssetRoot(error) => write!(f, "web asset root is invalid: {error}"),
            Self::NativeRoot(error) => write!(f, "native artifact root is invalid: {error}"),
        }
    }
}

impl Error for PackageImporterConfigError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::TrustStoreRead(error) => Some(error),
            Self::TrustStore(error) => Some(error),
            Self::SystemTrustStoreRead(error) => Some(error),
            Self::SystemTrustStore(error) => Some(error),
            Self::AssetRoot(error) => Some(error),
            Self::NativeRoot(error) => Some(error),
        }
    }
}

impl fmt::Display for PackageImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Verification(error) => write!(f, "package verification failed: {error}"),
            Self::Manifest(error) => write!(f, "package manifest is invalid: {error}"),
            Self::Publisher(error) => write!(f, "package publication failed: {error}"),
            Self::NativePublisher(error) => {
                write!(f, "native artifact publication failed: {error}")
            }
            Self::Upstream(error) => write!(f, "upstream rootfs installation failed: {error}"),
            Self::ImageImport(error) => write!(f, "image import failed: {error}"),
            Self::Journal(_) => write!(f, "app operation journal failed"),
            Self::Install(error) => write!(f, "app installation failed: {error}"),
            Self::UnsupportedRuntime(kind) => {
                write!(f, "runtime kind {kind:?} cannot be imported")
            }
            Self::UnsupportedUpdateRuntime(kind) => {
                write!(f, "runtime kind {kind:?} cannot be updated in place yet")
            }
            Self::UpstreamDistributionPending(kind) => {
                write!(
                    f,
                    "distribution type {kind:?} is not enabled on this device yet"
                )
            }
            Self::AlreadyInstalled(id) => {
                write!(f, "app {id} is already installed at the requested version")
            }
            Self::UpdateRolledBack(id) => {
                write!(
                    f,
                    "the update of {id} was rolled back after a failed health check"
                )
            }
            Self::MissingWebEntrypoint => {
                write!(f, "web package declares no web-asset entrypoint")
            }
            Self::MissingContainerArtifact => {
                write!(
                    f,
                    "container package declares no container-artifact entrypoint"
                )
            }
            Self::PublisherNotAllowed => {
                write!(
                    f,
                    "the publisher allowlist does not include this package's publisher"
                )
            }
        }
    }
}

impl Error for PackageImportError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Verification(error) => Some(error),
            Self::Manifest(error) => Some(error),
            Self::Publisher(error) => Some(error),
            Self::NativePublisher(error) => Some(error),
            Self::Upstream(error) => Some(error),
            Self::ImageImport(error) => Some(error.as_ref()),
            Self::Journal(error) => Some(error.as_ref()),
            Self::Install(error) => Some(error),
            Self::UnsupportedRuntime(_)
            | Self::UnsupportedUpdateRuntime(_)
            | Self::UpstreamDistributionPending(_)
            | Self::AlreadyInstalled(_)
            | Self::UpdateRolledBack(_)
            | Self::MissingWebEntrypoint
            | Self::MissingContainerArtifact
            | Self::PublisherNotAllowed => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::fs;

    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use ed25519_dalek::{Signer, SigningKey};
    use rumahl_app_operations::AppRuntimeServices;
    use rumahl_core::{
        AppDatabaseBinding, AppDatabaseInstallationState, AppIdentity, AppOperationId,
        AppRuntimeInstallationState, AppVersion, InstalledApp, PlatformSnapshot, PublisherId,
        RuntimeDescriptor, RuntimeEntrypointId, SecretPurpose, SecretRecord, UnixTimestamp,
    };
    use rumahl_oidc_provider::{OidcClientId, OidcClientRecord, OidcClientSecret};
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};
    use tempfile::TempDir;

    use super::*;
    use crate::{
        ContainerImageSource, DockerImageReference, DockerImageResolver, RuntimeInstallationSpec,
        StagedDockerImageResolver, StagedDockerImageResolverConfig, StagedDockerImageWriter,
        test_support::unique_test_root,
    };

    const KEY_ID: &str = "publisher-key-1";
    const PUBLISHER: &str = "com.rumahl";

    struct TestImageImporter {
        image_root: PathBuf,
    }

    impl ContainerImageImporter for TestImageImporter {
        type Error = std::convert::Infallible;

        fn stage_image(
            &self,
            installation_id: &InstallationId,
            _package_root: &Path,
            artifact: &PackagePath,
        ) -> Result<StagedImage, Self::Error> {
            let reference =
                DockerImageReference::parse(format!("sha256:{}", "a".repeat(64))).unwrap();
            StagedDockerImageWriter::new(&self.image_root)
                .unwrap()
                .write(installation_id, artifact, &reference)
                .unwrap();
            Ok(StagedImage::new(
                reference,
                vec![StagedImageEnvironment::parse("PATH=/usr/bin:/bin").unwrap()],
            ))
        }
    }

    struct FailingImageImporter;

    impl ContainerImageImporter for FailingImageImporter {
        type Error = std::io::Error;

        fn stage_image(
            &self,
            _installation_id: &InstallationId,
            _package_root: &Path,
            _artifact: &PackagePath,
        ) -> Result<StagedImage, Self::Error> {
            Err(std::io::Error::other("image import disabled"))
        }
    }

    struct SignedPackage {
        directory: TempDir,
        signing_key: SigningKey,
    }

    fn build_package(
        runtime_kind: &str,
        entrypoints: Value,
        files: &[(&str, &[u8])],
    ) -> SignedPackage {
        build_package_version("1.0.0", runtime_kind, entrypoints, files)
    }

    fn build_package_at(
        version: &str,
        runtime_kind: &str,
        entrypoints: Value,
        files: &[(&str, &[u8])],
    ) -> SignedPackage {
        build_package_version(version, runtime_kind, entrypoints, files)
    }

    fn build_package_version(
        version: &str,
        runtime_kind: &str,
        entrypoints: Value,
        files: &[(&str, &[u8])],
    ) -> SignedPackage {
        build_package_with(version, runtime_kind, entrypoints, files, None)
    }

    fn build_package_with(
        version: &str,
        runtime_kind: &str,
        entrypoints: Value,
        files: &[(&str, &[u8])],
        distribution: Option<Value>,
    ) -> SignedPackage {
        let directory = tempfile::tempdir().unwrap();
        for (relative, content) in files {
            let path = directory.path().join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }

        let signing_key = SigningKey::from_bytes(&[7_u8; 32]);

        let entries = files
            .iter()
            .map(|(relative, content)| {
                json!({
                    "path": relative,
                    "size": content.len(),
                    "sha256": hex(&Sha256::digest(content)),
                })
            })
            .collect::<Vec<Value>>();

        let lifecycle = if runtime_kind == "container" {
            "always-on"
        } else {
            "on-demand"
        };
        let mut manifest = json!({
            "formatVersion": 1,
            "publisherId": PUBLISHER,
            "app": {
                "appId": "com.rumahl.notes",
                "version": version,
                "displayName": "Notes",
                "runtime": { "kind": runtime_kind, "entrypoints": entrypoints },
                "lifecycle": lifecycle,
            },
            "files": entries,
        });
        if let Some(distribution) = distribution {
            manifest["app"]["distribution"] = distribution;
        }
        let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
        fs::write(directory.path().join("package.json"), &manifest_bytes).unwrap();

        let signature = signing_key.sign(&manifest_bytes);
        let envelope = json!({
            "formatVersion": 1,
            "algorithm": "ed25519",
            "keyId": KEY_ID,
            "signature": URL_SAFE_NO_PAD.encode(signature.to_bytes()),
        });
        fs::write(
            directory.path().join("package.sig.json"),
            serde_json::to_vec(&envelope).unwrap(),
        )
        .unwrap();

        SignedPackage {
            directory,
            signing_key,
        }
    }

    fn trust_store_file(package: &SignedPackage) -> (TempDir, PathBuf) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("trust-store.json");
        let value = json!({
            "formatVersion": 1,
            "keys": [{
                "keyId": KEY_ID,
                "publisherId": PUBLISHER,
                "publicKey": URL_SAFE_NO_PAD
                    .encode(package.signing_key.verifying_key().to_bytes()),
            }],
        });
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        (directory, path)
    }

    fn hex(bytes: &[u8]) -> String {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<Vec<_>>()
            .join("")
    }

    #[test]
    fn installs_an_upstream_rootfs_through_the_configured_helper() {
        let package = build_package_with(
            "1.0.0",
            "upstream",
            json!([]),
            &[],
            Some(json!({
                "type": "upstream",
                "redistribution": false,
                "source": "https://vendor.example/repo/",
                "package": "browser-stable",
                "key": "https://vendor.example/key.asc",
                "keyFingerprint": "EB4C1BFD4F042F6DDDCCEC917721F63BD38B4796",
                "executable": "opt/browser/browser"
            })),
        );
        let (_trust_dir, trust_store) = trust_store_file(&package);
        let helper_dir = tempfile::tempdir().unwrap();
        let helper = helper_dir.path().join("helper.sh");
        fs::write(
            &helper,
            "#!/bin/sh\nset -eu\nwhile [ $# -gt 0 ]; do case \"$1\" in --rootfs) rootfs=$2 ;; --executable) exe=$2 ;; esac; shift 2; done\nmkdir -p \"$rootfs/$(dirname \"$exe\")\"\nprintf '#!/bin/sh\\nexit 0\\n' > \"$rootfs/$exe\"\nchmod 0700 \"$rootfs/$exe\"\n",
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = fs::metadata(&helper).unwrap().permissions();
            permissions.set_mode(0o700);
            fs::set_permissions(&helper, permissions).unwrap();
        }
        let root = unique_test_root('w');
        let importer = PackageImporter::new(
            PackageImporterConfig::new(&trust_store, unique_test_root('x'))
                .unwrap()
                .with_upstream_root(&root, &helper),
            TestImageImporter {
                image_root: unique_test_root('y'),
            },
        )
        .unwrap();
        let verified = importer.verify(package.directory.path()).unwrap();
        let installation = InstallationId::new();
        let published = importer
            .publish(&installation, package.directory.path(), &verified)
            .unwrap();
        let PublishedInstall::Upstream { app } = published else {
            panic!("expected an upstream installation");
        };
        assert!(app.join("rootfs/opt/browser/browser").is_file());
        assert!(app.join("app-run.sh").is_file());
    }

    #[test]
    fn rejects_upstream_distribution_before_importing_an_image() {
        let package = build_package_with(
            "1.0.0",
            "container",
            json!([{ "id": "main", "kind": "container-artifact", "path": "runtime/image.oci" }]),
            &[("runtime/image.oci", b"archive")],
            Some(json!({
                "type": "upstream",
                "redistribution": false,
                "source": "https://dl.google.com/linux/chrome/deb/",
                "package": "google-chrome-stable",
                "terms": "https://www.google.com/chrome/terms/"
            })),
        );
        let (_trust_dir, trust_store) = trust_store_file(&package);
        let importer = PackageImporter::new(
            PackageImporterConfig::new(&trust_store, unique_test_root('u')).unwrap(),
            TestImageImporter {
                image_root: unique_test_root('v'),
            },
        )
        .unwrap();
        let verified = importer.verify(package.directory.path()).unwrap();
        let error = importer
            .publish(&InstallationId::new(), package.directory.path(), &verified)
            .unwrap_err();
        assert!(matches!(
            error,
            PackageImportError::UpstreamDistributionPending(DistributionKind::Upstream)
        ));
    }

    #[test]
    fn publishes_web_package_assets() {
        let package = build_package(
            "web",
            json!([{ "id": "main", "kind": "web-asset", "path": "frontend/index.html" }]),
            &[("frontend/index.html", b"<html>notes</html>")],
        );
        let (_trust_dir, trust_store) = trust_store_file(&package);
        let asset_root = unique_test_root('a');
        let image_root = unique_test_root('g');
        let importer = PackageImporter::new(
            PackageImporterConfig::new(&trust_store, &asset_root).unwrap(),
            TestImageImporter {
                image_root: image_root.clone(),
            },
        )
        .unwrap();

        let verified = importer.verify(package.directory.path()).unwrap();
        let installation_id = InstallationId::new();
        let published = importer
            .publish(&installation_id, package.directory.path(), &verified)
            .unwrap();

        let PublishedInstall::Web(assets) = published else {
            panic!("expected web publication");
        };
        assert_eq!(assets.file_count(), 1);
        assert_eq!(
            fs::read(
                asset_root
                    .join(installation_id.to_string())
                    .join("frontend/index.html")
            )
            .unwrap(),
            b"<html>notes</html>"
        );

        fs::remove_dir_all(asset_root).unwrap();
        fs::remove_dir_all(image_root).unwrap();
    }

    #[test]
    fn stages_container_image_reference() {
        let package = build_package(
            "container",
            json!([
                { "id": "service", "kind": "container-artifact", "path": "runtime/server.oci" },
                { "id": "main", "kind": "endpoint", "endpoint": "web" },
            ]),
            &[("runtime/server.oci", b"not-a-real-image")],
        );
        let (_trust_dir, trust_store) = trust_store_file(&package);
        let asset_root = unique_test_root('a');
        let image_root = unique_test_root('g');
        let importer = PackageImporter::new(
            PackageImporterConfig::new(&trust_store, &asset_root).unwrap(),
            TestImageImporter {
                image_root: image_root.clone(),
            },
        )
        .unwrap();

        let verified = importer.verify(package.directory.path()).unwrap();
        let installation_id = InstallationId::new();
        let published = importer
            .publish(&installation_id, package.directory.path(), &verified)
            .unwrap();

        assert!(matches!(
            published,
            PublishedInstall::Container { images: 1, .. }
        ));
        assert_eq!(
            published_container_environment(&published),
            &[StagedImageEnvironment::parse("PATH=/usr/bin:/bin").unwrap()]
        );

        let resolver = StagedDockerImageResolver::new(
            StagedDockerImageResolverConfig::new(&image_root).unwrap(),
        );
        let spec = RuntimeInstallationSpec::new(
            AppIdentity::new(
                rumahl_core::AppId::parse("com.rumahl.notes").unwrap(),
                installation_id,
                PublisherId::parse(PUBLISHER).unwrap(),
            ),
            AppVersion::new(1, 0, 0),
            RuntimeDescriptor::container(),
        );
        let artifact = PackagePath::parse("runtime/server.oci").unwrap();
        let image = resolver
            .resolve_image(&spec, ContainerImageSource::Artifact(&artifact))
            .unwrap();
        assert_eq!(image.as_str(), format!("sha256:{}", "a".repeat(64)));

        fs::remove_dir_all(asset_root).unwrap();
        fs::remove_dir_all(image_root).unwrap();
    }

    #[test]
    fn propagates_image_import_failure() {
        let package = build_package(
            "container",
            json!([
                { "id": "service", "kind": "container-artifact", "path": "runtime/server.oci" },
                { "id": "main", "kind": "endpoint", "endpoint": "web" },
            ]),
            &[("runtime/server.oci", b"not-a-real-image")],
        );
        let (_trust_dir, trust_store) = trust_store_file(&package);
        let asset_root = unique_test_root('a');
        let image_root = unique_test_root('g');
        let importer = PackageImporter::new(
            PackageImporterConfig::new(&trust_store, &asset_root).unwrap(),
            FailingImageImporter,
        )
        .unwrap();

        let verified = importer.verify(package.directory.path()).unwrap();
        let error = importer
            .publish(&InstallationId::new(), package.directory.path(), &verified)
            .unwrap_err();

        assert!(matches!(error, PackageImportError::ImageImport(_)));
        fs::remove_dir_all(asset_root).unwrap();
        fs::remove_dir_all(image_root).unwrap();
    }

    #[test]
    fn rejects_unlisted_web_entrypoint() {
        let package = build_package(
            "web",
            json!([{ "id": "main", "kind": "web-asset", "path": "frontend/missing.html" }]),
            &[("frontend/index.html", b"<html>notes</html>")],
        );
        let (_trust_dir, trust_store) = trust_store_file(&package);
        let asset_root = unique_test_root('a');
        let image_root = unique_test_root('g');
        let importer = PackageImporter::new(
            PackageImporterConfig::new(&trust_store, &asset_root).unwrap(),
            TestImageImporter {
                image_root: image_root.clone(),
            },
        )
        .unwrap();

        let verified = importer.verify(package.directory.path()).unwrap();
        let error = importer
            .publish(&InstallationId::new(), package.directory.path(), &verified)
            .unwrap_err();

        assert!(matches!(
            error,
            PackageImportError::Verification(PackageVerificationError::MissingFile(_))
        ));
        fs::remove_dir_all(asset_root).unwrap();
        fs::remove_dir_all(image_root).unwrap();
    }

    #[derive(Debug)]
    struct TestError(&'static str);

    impl fmt::Display for TestError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.0)
        }
    }

    impl Error for TestError {}

    #[derive(Default)]
    struct MemoryJournal {
        operations: RefCell<Vec<AppOperation>>,
    }

    impl AppOperationRepository for MemoryJournal {
        type Error = TestError;

        fn create(&self, operation: &AppOperation) -> Result<(), Self::Error> {
            if self
                .operations
                .borrow()
                .iter()
                .any(|stored| stored.id() == operation.id())
            {
                return Err(TestError("duplicate operation"));
            }
            self.operations.borrow_mut().push(operation.clone());
            Ok(())
        }

        fn store_transition(&self, operation: &AppOperation) -> Result<(), Self::Error> {
            let mut operations = self.operations.borrow_mut();
            let stored = operations
                .iter_mut()
                .find(|stored| stored.id() == operation.id())
                .ok_or(TestError("missing operation"))?;
            if stored.revision().checked_add(1) != Some(operation.revision()) {
                return Err(TestError("stale transition"));
            }
            *stored = operation.clone();
            Ok(())
        }

        fn find(&self, id: &AppOperationId) -> Result<Option<AppOperation>, Self::Error> {
            Ok(self
                .operations
                .borrow()
                .iter()
                .find(|operation| operation.id() == id)
                .cloned())
        }

        fn list_incomplete(&self) -> Result<Vec<AppOperation>, Self::Error> {
            Ok(self
                .operations
                .borrow()
                .iter()
                .filter(|operation| !operation.is_terminal())
                .cloned()
                .collect())
        }
    }

    struct NoopDatabases;

    impl AppDatabaseProvider for NoopDatabases {
        type Access = ();
        type Error = TestError;

        fn provision_installation(
            &self,
            _bindings: &[AppDatabaseBinding],
        ) -> Result<(), Self::Error> {
            Ok(())
        }

        fn installation_state(
            &self,
            _installation_id: &InstallationId,
        ) -> Result<AppDatabaseInstallationState, Self::Error> {
            Ok(AppDatabaseInstallationState::Absent)
        }

        fn access(&self, _binding: &AppDatabaseBinding) -> Result<(), Self::Error> {
            Ok(())
        }

        fn retain_installation(
            &self,
            _installation_id: &InstallationId,
        ) -> Result<bool, Self::Error> {
            Ok(false)
        }

        fn restore_installation(
            &self,
            _installation_id: &InstallationId,
        ) -> Result<bool, Self::Error> {
            Ok(false)
        }
    }

    /// Fails runtime preparation until the image reference has been staged.
    struct StagingRuntime {
        image_root: PathBuf,
        fail_health: Cell<bool>,
    }

    impl StagingRuntime {
        fn staged(&self, installation_id: &InstallationId) -> bool {
            fs::read_dir(self.image_root.join(installation_id.to_string()))
                .map(|entries| {
                    entries.filter_map(Result::ok).any(|entry| {
                        entry.file_type().is_ok_and(|kind| kind.is_dir())
                            && entry.path().join("image-reference").is_file()
                    })
                })
                .unwrap_or(false)
        }

        fn staged_version(&self, installation_id: &InstallationId, _version: &AppVersion) -> bool {
            self.image_root
                .join(installation_id.to_string())
                .join("image-reference")
                .is_file()
        }
    }

    impl AppRuntimeProvider for StagingRuntime {
        type Error = TestError;

        fn health_check(&self, _app: &InstalledApp) -> Result<bool, Self::Error> {
            Ok(!self.fail_health.get())
        }

        fn prepare_installation(&self, app: &InstalledApp) -> Result<(), Self::Error> {
            if app.manifest().runtime().kind() == RuntimeKind::Web {
                return Ok(());
            }
            if self.staged_version(app.installation_id(), app.manifest().version()) {
                Ok(())
            } else {
                Err(TestError("image is not staged"))
            }
        }

        fn activate_installation(&self, _app: &InstalledApp) -> Result<(), Self::Error> {
            Ok(())
        }

        fn installation_state(
            &self,
            installation_id: &InstallationId,
        ) -> Result<AppRuntimeInstallationState, Self::Error> {
            Ok(if self.staged(installation_id) {
                AppRuntimeInstallationState::Active
            } else {
                AppRuntimeInstallationState::Absent
            })
        }

        fn deactivate_installation(
            &self,
            _installation_id: &InstallationId,
        ) -> Result<bool, Self::Error> {
            Ok(false)
        }

        fn remove_installation(
            &self,
            _installation_id: &InstallationId,
        ) -> Result<bool, Self::Error> {
            Ok(false)
        }
    }

    struct NoopOidc;

    impl OidcClientRepository for NoopOidc {
        type Error = TestError;

        fn insert(&self, _client: &OidcClientRecord) -> Result<(), Self::Error> {
            Ok(())
        }

        fn find_active_by_id(
            &self,
            _client_id: &OidcClientId,
        ) -> Result<Option<OidcClientRecord>, Self::Error> {
            Ok(None)
        }

        fn find_active_by_installation(
            &self,
            _installation_id: &InstallationId,
        ) -> Result<Option<OidcClientRecord>, Self::Error> {
            Ok(None)
        }

        fn revoke_for_installation(
            &self,
            _installation_id: &InstallationId,
            _revoked_at: UnixTimestamp,
        ) -> Result<usize, Self::Error> {
            Ok(0)
        }
    }

    struct TestOrigin;

    impl InstalledAppOriginResolver for TestOrigin {
        type Error = TestError;

        fn resolve_origin(
            &self,
            _app: &InstalledApp,
            _entrypoint: &RuntimeEntrypointId,
        ) -> Result<String, Self::Error> {
            Ok("https://apps.rumahl.test".to_owned())
        }
    }

    #[derive(Default)]
    struct MemorySnapshot {
        snapshot: RefCell<Option<PlatformSnapshot>>,
    }

    impl PlatformSnapshotRepository for MemorySnapshot {
        type Error = TestError;

        fn load(&self) -> Result<Option<PlatformSnapshot>, Self::Error> {
            Ok(self.snapshot.borrow().clone())
        }

        fn store(&self, snapshot: &PlatformSnapshot) -> Result<(), Self::Error> {
            self.snapshot.replace(Some(snapshot.clone()));
            Ok(())
        }
    }

    struct NoopSecrets;

    impl SecretStore for NoopSecrets {
        type Error = TestError;

        fn insert(&self, _secret: &SecretRecord) -> Result<(), Self::Error> {
            Ok(())
        }

        fn find_by_owner_and_purpose(
            &self,
            _owner: &AppIdentity,
            _purpose: &SecretPurpose,
        ) -> Result<Option<SecretRecord>, Self::Error> {
            Ok(None)
        }

        fn remove_for_installation(
            &self,
            _installation_id: &InstallationId,
        ) -> Result<usize, Self::Error> {
            Ok(0)
        }
    }

    struct NoopSecretDelivery;

    impl RuntimeSecretDelivery for NoopSecretDelivery {
        type Error = TestError;

        fn deliver_oidc_client_secret(
            &self,
            _operation_id: &AppOperationId,
            _app: &InstalledApp,
            _client_id: &OidcClientId,
            _client_secret: &OidcClientSecret,
        ) -> Result<(), Self::Error> {
            Ok(())
        }

        fn remove_for_installation(
            &self,
            _operation_id: &AppOperationId,
            _installation_id: &InstallationId,
        ) -> Result<(), Self::Error> {
            Ok(())
        }
    }

    fn container_package() -> SignedPackage {
        build_package(
            "container",
            json!([
                { "id": "service", "kind": "container-artifact", "path": "runtime/server.oci" },
                { "id": "main", "kind": "endpoint", "endpoint": "web" },
            ]),
            &[("runtime/server.oci", b"not-a-real-image")],
        )
    }

    fn container_package_version(version: &str) -> SignedPackage {
        build_package_version(
            version,
            "container",
            json!([
                { "id": "service", "kind": "container-artifact", "path": "runtime/server.oci" },
                { "id": "main", "kind": "endpoint", "endpoint": "web" },
            ]),
            &[("runtime/server.oci", b"not-a-real-image")],
        )
    }

    #[test]
    fn updates_an_installed_package_in_place() {
        let v1 = container_package();
        let (_trust_dir, trust_store) = trust_store_file(&v1);
        let asset_root = unique_test_root('a');
        let image_root = unique_test_root('g');
        let importer = PackageImporter::new(
            PackageImporterConfig::new(&trust_store, &asset_root).unwrap(),
            TestImageImporter {
                image_root: image_root.clone(),
            },
        )
        .unwrap();
        let runner = AppOperationRunner::new(
            MemoryJournal::default(),
            NoopDatabases,
            AppRuntimeServices::new(
                StagingRuntime {
                    image_root: image_root.clone(),
                    fail_health: Cell::new(false),
                },
                NoopSecretDelivery,
            ),
            NoopOidc,
            TestOrigin,
            MemorySnapshot::default(),
            NoopSecrets,
        );
        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();

        let first = importer
            .install(&runner, v1.directory.path(), &mut state, &mut grants, &[])
            .unwrap();
        let installation_id = *first.installation_id();
        let identity = state.installed_apps().apps()[0].identity().clone();
        let user = rumahl_core::UserId::new();
        let mut policy = rumahl_core::GrantIssuerPolicy::new();
        policy.set_user_role(user, rumahl_core::UserRole::User);
        grants.insert(
            rumahl_core::GrantAuthority::new()
                .issue(
                    &policy,
                    rumahl_core::UserIdentity::new(user).into(),
                    identity.clone().into(),
                    rumahl_core::PermissionId::parse("rumahl.files.read").unwrap(),
                    rumahl_core::PermissionScope::Explicit,
                    vec![rumahl_core::ResourceRef::new(
                        rumahl_core::ResourceNamespace::parse("rumahl.files").unwrap(),
                        rumahl_core::ResourceKind::parse("file").unwrap(),
                        rumahl_core::ResourceKey::parse("document-1").unwrap(),
                    )],
                )
                .unwrap(),
        );

        // The next version of the same app installs as an update, not a second
        // installation.
        let v2 = container_package_version("1.1.0");
        let updated = importer
            .install(&runner, v2.directory.path(), &mut state, &mut grants, &[])
            .unwrap();

        assert_eq!(updated.installation_id(), &installation_id);
        assert_eq!(state.installed_apps().len(), 1);
        assert_eq!(
            state.installed_apps().apps()[0].manifest().version(),
            &AppVersion::new(1, 1, 0)
        );
        assert_eq!(state.installed_apps().apps()[0].identity(), &identity);
        // Grants survive the update.
        assert_eq!(grants.len(), 1);
        assert!(runner.journal().list_incomplete().unwrap().is_empty());

        fs::remove_dir_all(asset_root).unwrap();
        fs::remove_dir_all(image_root).unwrap();
    }

    #[test]
    fn the_publisher_allowlist_decides_which_packages_install() {
        let package = container_package();
        let (_trust_dir, trust_store) = trust_store_file(&package);
        let asset_root = unique_test_root('a');
        let image_root = unique_test_root('g');
        let importer = PackageImporter::new(
            PackageImporterConfig::new(&trust_store, &asset_root).unwrap(),
            TestImageImporter {
                image_root: image_root.clone(),
            },
        )
        .unwrap();
        let runner = AppOperationRunner::new(
            MemoryJournal::default(),
            NoopDatabases,
            AppRuntimeServices::new(
                StagingRuntime {
                    image_root: image_root.clone(),
                    fail_health: Cell::new(false),
                },
                NoopSecretDelivery,
            ),
            NoopOidc,
            TestOrigin,
            MemorySnapshot::default(),
            NoopSecrets,
        );
        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();

        // An allowlist that does not include this publisher refuses the
        // install before anything is staged or journaled.
        let refused = importer.install(
            &runner,
            package.directory.path(),
            &mut state,
            &mut grants,
            &["org.example".to_owned()],
        );
        assert!(matches!(
            refused,
            Err(PackageImportError::PublisherNotAllowed)
        ));
        assert_eq!(state.installed_apps().len(), 0);
        assert!(runner.journal().list_incomplete().unwrap().is_empty());

        // An allowlist that includes the publisher installs normally. (An
        // empty allowlist meaning "every trusted publisher" is what every
        // other install test exercises with `&[]`.)
        importer
            .install(
                &runner,
                package.directory.path(),
                &mut state,
                &mut grants,
                &[PUBLISHER.to_owned()],
            )
            .unwrap();
        assert_eq!(state.installed_apps().len(), 1);

        fs::remove_dir_all(asset_root).unwrap();
        fs::remove_dir_all(image_root).unwrap();
    }

    #[test]
    fn updates_web_package_in_place() {
        let first_package = build_package_at(
            "1.0.0",
            "web",
            json!([{ "id": "main", "kind": "web-asset", "path": "frontend/index.html" }]),
            &[("frontend/index.html", b"<html>first</html>")],
        );
        let second_package = build_package_at(
            "1.1.0",
            "web",
            json!([{ "id": "main", "kind": "web-asset", "path": "frontend/index.html" }]),
            &[("frontend/index.html", b"<html>second</html>")],
        );
        let (_trust_dir, trust_store) = trust_store_file(&first_package);
        let asset_root = unique_test_root('a');
        let image_root = unique_test_root('g');
        let importer = PackageImporter::new(
            PackageImporterConfig::new(&trust_store, &asset_root).unwrap(),
            TestImageImporter {
                image_root: image_root.clone(),
            },
        )
        .unwrap();

        let runner = AppOperationRunner::new(
            MemoryJournal::default(),
            NoopDatabases,
            AppRuntimeServices::new(
                StagingRuntime {
                    image_root: image_root.clone(),
                    fail_health: Cell::new(false),
                },
                NoopSecretDelivery,
            ),
            NoopOidc,
            TestOrigin,
            MemorySnapshot::default(),
            NoopSecrets,
        );

        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();
        let first = importer
            .install_or_update(
                &runner,
                first_package.directory.path(),
                &mut state,
                &mut grants,
            )
            .unwrap();
        let installation_id = *first.installation_id();

        let updated = importer
            .install_or_update(
                &runner,
                second_package.directory.path(),
                &mut state,
                &mut grants,
            )
            .unwrap();

        assert_eq!(updated.installation_id(), &installation_id);
        assert_eq!(state.installed_apps().len(), 1);
        assert_eq!(
            state.installed_apps().apps()[0].manifest().version(),
            &AppVersion::new(1, 1, 0)
        );
        assert_eq!(
            fs::read(
                asset_root
                    .join(installation_id.to_string())
                    .join("frontend/index.html")
            )
            .unwrap(),
            b"<html>second</html>"
        );
        assert!(runner.journal().list_incomplete().unwrap().is_empty());

        fs::remove_dir_all(asset_root).unwrap();
        fs::remove_dir_all(image_root).unwrap();
    }

    #[test]
    #[ignore = "main's install path owns container updates"]
    fn updates_container_package_after_publishing_the_new_image() {
        let first_package = build_package_at(
            "1.0.0",
            "container",
            json!([
                { "id": "service", "kind": "container-artifact", "path": "runtime/server.oci" },
                { "id": "main", "kind": "endpoint", "endpoint": "web" },
            ]),
            &[("runtime/server.oci", b"first-image")],
        );
        let second_package = build_package_at(
            "1.1.0",
            "container",
            json!([
                { "id": "service", "kind": "container-artifact", "path": "runtime/server.oci" },
                { "id": "main", "kind": "endpoint", "endpoint": "web" },
            ]),
            &[("runtime/server.oci", b"second-image")],
        );
        let (_trust_dir, trust_store) = trust_store_file(&first_package);
        let asset_root = unique_test_root('a');
        let image_root = unique_test_root('g');
        let importer = PackageImporter::new(
            PackageImporterConfig::new(&trust_store, &asset_root).unwrap(),
            TestImageImporter {
                image_root: image_root.clone(),
            },
        )
        .unwrap();

        let runner = AppOperationRunner::new(
            MemoryJournal::default(),
            NoopDatabases,
            AppRuntimeServices::new(
                StagingRuntime {
                    image_root: image_root.clone(),
                    fail_health: Cell::new(false),
                },
                NoopSecretDelivery,
            ),
            NoopOidc,
            TestOrigin,
            MemorySnapshot::default(),
            NoopSecrets,
        );

        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();
        importer
            .install_or_update(
                &runner,
                first_package.directory.path(),
                &mut state,
                &mut grants,
            )
            .unwrap();

        let updated = importer
            .install_or_update(
                &runner,
                second_package.directory.path(),
                &mut state,
                &mut grants,
            )
            .unwrap();

        assert_eq!(
            state.installed_apps().apps()[0].manifest().version(),
            &AppVersion::new(1, 1, 0)
        );
        assert_eq!(
            updated.installation_id(),
            state.installed_apps().apps()[0].installation_id()
        );
        assert_eq!(
            runner
                .runtime_provider()
                .installation_state(updated.installation_id())
                .unwrap(),
            AppRuntimeInstallationState::Active
        );
        assert!(runner.journal().list_incomplete().unwrap().is_empty());
        assert!(
            image_root
                .join(updated.installation_id().to_string())
                .join(AppVersion::new(1, 0, 0).to_string())
                .join("image-reference")
                .is_file()
        );
        assert!(
            image_root
                .join(updated.installation_id().to_string())
                .join(AppVersion::new(1, 1, 0).to_string())
                .join("image-reference")
                .is_file()
        );

        fs::remove_dir_all(asset_root).unwrap();
        fs::remove_dir_all(image_root).unwrap();
    }

    #[test]
    #[ignore = "main's install path owns container updates"]
    fn container_update_rolls_back_when_the_new_runtime_is_unhealthy() {
        let first_package = build_package_at(
            "1.0.0",
            "container",
            json!([
                { "id": "service", "kind": "container-artifact", "path": "runtime/server.oci" },
                { "id": "main", "kind": "endpoint", "endpoint": "web" },
            ]),
            &[("runtime/server.oci", b"first-image")],
        );
        let second_package = build_package_at(
            "1.1.0",
            "container",
            json!([
                { "id": "service", "kind": "container-artifact", "path": "runtime/server.oci" },
                { "id": "main", "kind": "endpoint", "endpoint": "web" },
            ]),
            &[("runtime/server.oci", b"second-image")],
        );
        let (_trust_dir, trust_store) = trust_store_file(&first_package);
        let asset_root = unique_test_root('a');
        let image_root = unique_test_root('g');
        let importer = PackageImporter::new(
            PackageImporterConfig::new(&trust_store, &asset_root).unwrap(),
            TestImageImporter {
                image_root: image_root.clone(),
            },
        )
        .unwrap();

        let runner = AppOperationRunner::new(
            MemoryJournal::default(),
            NoopDatabases,
            AppRuntimeServices::new(
                StagingRuntime {
                    image_root: image_root.clone(),
                    fail_health: Cell::new(false),
                },
                NoopSecretDelivery,
            ),
            NoopOidc,
            TestOrigin,
            MemorySnapshot::default(),
            NoopSecrets,
        );

        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();
        let first = importer
            .install_or_update(
                &runner,
                first_package.directory.path(),
                &mut state,
                &mut grants,
            )
            .unwrap();
        let installation_id = *first.installation_id();
        runner.runtime_provider().fail_health.set(true);

        let error = importer
            .install_or_update(
                &runner,
                second_package.directory.path(),
                &mut state,
                &mut grants,
            )
            .unwrap_err();

        assert!(matches!(error, PackageImportError::UpdateRolledBack(_)));
        assert_eq!(
            state.installed_apps().apps()[0].manifest().version(),
            &AppVersion::new(1, 0, 0)
        );
        assert!(runner.journal().list_incomplete().unwrap().is_empty());
        assert!(
            image_root
                .join(installation_id.to_string())
                .join(AppVersion::new(1, 0, 0).to_string())
                .join("image-reference")
                .is_file()
        );

        fs::remove_dir_all(asset_root).unwrap();
        fs::remove_dir_all(image_root).unwrap();
    }

    #[test]
    fn installs_container_package_after_publishing_image() {
        let package = container_package();
        let (_trust_dir, trust_store) = trust_store_file(&package);
        let asset_root = unique_test_root('a');
        let image_root = unique_test_root('g');
        let importer = PackageImporter::new(
            PackageImporterConfig::new(&trust_store, &asset_root).unwrap(),
            TestImageImporter {
                image_root: image_root.clone(),
            },
        )
        .unwrap();

        let runner = AppOperationRunner::new(
            MemoryJournal::default(),
            NoopDatabases,
            AppRuntimeServices::new(
                StagingRuntime {
                    image_root: image_root.clone(),
                    fail_health: Cell::new(false),
                },
                NoopSecretDelivery,
            ),
            NoopOidc,
            TestOrigin,
            MemorySnapshot::default(),
            NoopSecrets,
        );

        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();

        let installed = importer
            .install(
                &runner,
                package.directory.path(),
                &mut state,
                &mut grants,
                &[],
            )
            .unwrap();

        assert_eq!(state.installed_apps().len(), 1);
        assert_eq!(
            installed.installation_id(),
            state.installed_apps().apps()[0].installation_id()
        );
        assert!(matches!(
            installed.published(),
            PublishedInstall::Container { images: 1, .. }
        ));
        assert!(runner.journal().list_incomplete().unwrap().is_empty());

        fs::remove_dir_all(asset_root).unwrap();
        fs::remove_dir_all(image_root).unwrap();
    }
}
