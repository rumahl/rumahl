use std::collections::HashSet;
use std::error::Error;
use std::fmt;

use rumahl_core::{
    AppId, AppManifest, AppSettingDeclaration, AppSettingDefault, AppSettingKey, AppSettingKind,
    AppSettingOption, AppVersion, CapabilityId, ConnectorDeclaration, ConnectorTarget,
    ContainerCapability, ContainerDevice, ContainerEndpointProtocol, ContainerEnvironment,
    ContainerEnvironmentName, ContainerEnvironmentValue, ContainerHttpEndpoint,
    ContainerHttpEndpointError, ContainerImageReference, ContainerNetwork, ContainerPath,
    ContainerPort, ContainerPortProtocol, ContainerService, ContainerServiceError, ContainerSysctl,
    ContainerUser, ContainerVolume, ContributionId, NativeArtifact, NativeArtifactError,
    PackagePath, PermissionId, PermissionRequest, PermissionScope, PreferredStreamSize,
    PublisherId, RuntimeDescriptor, RuntimeEndpointId, RuntimeEntrypoint, RuntimeEntrypointId,
    RuntimeEntrypointKind, RuntimeKind, RuntimeLifecycle, StreamPresentation, SurfaceDeclaration,
    SurfaceIcon, SurfaceKind, SurfacePlacement, SurfaceSize, SurfaceSlot, SurfaceTone,
    SystemAppKind,
};
use serde::Deserialize;

use crate::digest::{parse_sha256_hex, to_hex};

/// File name of the signed package manifest inside a package root.
pub const MANIFEST_FILE: &str = "package.json";

/// Upper bound for the manifest document itself.
pub const MAX_MANIFEST_BYTES: usize = 1024 * 1024;

/// Upper bound for the number of payload files a package may declare.
pub const MAX_FILES: usize = 2048;

/// Upper bound for any single payload file.
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// Upper bound for the summed size of all declared payload files.
pub const MAX_PACKAGE_BYTES: u64 = 256 * 1024 * 1024;

const FORMAT_VERSION: u32 = 1;
const MAX_DISPLAY_NAME_CHARACTERS: usize = 120;

/// A validated application package manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageManifest {
    format_version: u32,
    publisher_id: PublisherId,
    app: PackageAppManifest,
    icon: Option<String>,
    icon_path: Option<String>,
    store_icon: Option<String>,
    store_icon_path: Option<String>,
    files: Vec<PackageFile>,
}

/// The application identity and runtime declared by a package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageAppManifest {
    app_id: AppId,
    version: AppVersion,
    display_name: String,
    runtime: RuntimeDescriptor,
    lifecycle: RuntimeLifecycle,
    permissions: Vec<PermissionRequest>,
    provided_capabilities: Vec<CapabilityId>,
    connectors: Vec<ConnectorDeclaration>,
    settings: Vec<AppSettingDeclaration>,
    surfaces: Vec<SurfaceDeclaration>,
    stream_presentation: Option<StreamPresentation>,
    system: Option<SystemAppKind>,
    service_provider: Option<rumahl_core::ServiceProvider>,
    distribution: Option<AppDistribution>,
    icon: Option<String>,
    icon_path: Option<String>,
    store_icon: Option<String>,
    store_icon_path: Option<String>,
}

/// How the software is obtained, as declared inside the signed manifest.
///
/// `Bundled` is the normal signed package. `Upstream` means the platform must
/// fetch the vendor's package at install time; `External` only links to the
/// vendor's own installer. The platform still has to accept and verify the
/// vendor path before either can install.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistributionKind {
    Bundled,
    Upstream,
    External,
}

impl DistributionKind {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "bundled" => Some(Self::Bundled),
            "upstream" => Some(Self::Upstream),
            "external" => Some(Self::External),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bundled => "bundled",
            Self::Upstream => "upstream",
            Self::External => "external",
        }
    }
}

/// Vendor distribution metadata signed with the package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppDistribution {
    kind: DistributionKind,
    redistribution: bool,
    source: Option<String>,
    package: Option<String>,
    terms: Option<String>,
    /// Vendor apt repository signing key for the rootfs installer.
    key: Option<String>,
    /// Pinned fingerprint of that key.
    key_fingerprint: Option<String>,
    /// Browser binary inside the extracted vendor rootfs.
    executable: Option<String>,
}

impl AppDistribution {
    pub fn kind(&self) -> DistributionKind {
        self.kind
    }

    pub fn redistribution(&self) -> bool {
        self.redistribution
    }

    pub fn source(&self) -> Option<&str> {
        self.source.as_deref()
    }

    pub fn package(&self) -> Option<&str> {
        self.package.as_deref()
    }

    pub fn terms(&self) -> Option<&str> {
        self.terms.as_deref()
    }

    pub fn key(&self) -> Option<&str> {
        self.key.as_deref()
    }

    pub fn key_fingerprint(&self) -> Option<&str> {
        self.key_fingerprint.as_deref()
    }

    pub fn executable(&self) -> Option<&str> {
        self.executable.as_deref()
    }
}

/// One payload file authenticated by the signed manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageFile {
    path: PackagePath,
    size: u64,
    sha256: [u8; 32],
}

#[derive(Debug)]
pub enum PackageManifestError {
    TooLarge,
    Malformed(serde_json::Error),
    UnsupportedFormatVersion(u32),
    InvalidPublisherId,
    InvalidAppId,
    InvalidVersion,
    EmptyDisplayName,
    DisplayNameTooLong,
    InvalidRuntimeKind(String),
    InvalidDistributionKind(String),
    InvalidDistributionUrl,
    InvalidDistributionPackage,
    InvalidDistributionKey,
    InvalidDistributionFingerprint,
    InvalidDistributionExecutable,
    MissingDistributionSource,
    DuplicateEntrypoint,
    InvalidRuntimeEntrypoint,
    InvalidEntrypointId,
    InvalidEntrypointKind(String),
    UnexpectedEntrypointField,
    InvalidEntrypointPath,
    InvalidEndpointId,
    InvalidContainerEndpoint(ContainerHttpEndpointError),
    InvalidNativeArtifact(NativeArtifactError),
    InvalidFilePath,
    InvalidFileDigest,
    DuplicateFile,
    TooManyFiles,
    FileTooLarge,
    PackageTooLarge,
    InvalidAppManifest,
    InvalidSetting,
    InvalidLifecycle,
    InvalidPermission,
    InvalidCapability,
    InvalidConnector,
    InvalidSurface,
    InvalidStreamPresentation,
    InvalidSystemKind,
    InvalidContainerImage(rumahl_core::ContainerImageReferenceError),
    InvalidContainerService(ContainerServiceError),
    InvalidContainerServiceId,
    InvalidContainerServiceField(&'static str),
    InvalidServiceEndpoint,
    DuplicateService,
    ContainerServicesWithPayload,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawManifest {
    format_version: u32,
    publisher_id: String,
    app: RawApp,
    #[serde(default)]
    files: Vec<RawFile>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    icon_path: Option<String>,
    #[serde(default)]
    store_icon: Option<String>,
    #[serde(default)]
    store_icon_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawApp {
    app_id: String,
    version: String,
    display_name: String,
    runtime: RawRuntime,
    #[serde(default)]
    lifecycle: Option<String>,
    #[serde(default)]
    permissions: Vec<RawPermission>,
    #[serde(default)]
    provided_capabilities: Vec<String>,
    #[serde(default)]
    connectors: Vec<RawConnector>,
    #[serde(default)]
    settings: Vec<RawSetting>,
    #[serde(default)]
    surfaces: Vec<RawSurface>,
    #[serde(default)]
    stream_presentation: Option<RawStreamPresentation>,
    #[serde(default)]
    system: Option<String>,
    #[serde(default)]
    service: Option<RawServiceProvider>,
    #[serde(default)]
    distribution: Option<RawDistribution>,
    /// Optional app artwork hints. The shell uses them for custom ZIPs and
    /// store packages; the signed payload still verifies every icon file like
    /// any other asset. `storeIcon*` may name a separate App Store listing
    /// icon; when only one icon is declared it is used for both.
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    icon_path: Option<String>,
    #[serde(default)]
    store_icon: Option<String>,
    #[serde(default)]
    store_icon_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawServiceProvider {
    kind: String,
    isolation: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawDistribution {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    redistribution: Option<bool>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    package: Option<String>,
    #[serde(default)]
    terms: Option<String>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    key_fingerprint: Option<String>,
    #[serde(default)]
    executable: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawStreamPresentation {
    app_entrypoint: String,
    #[serde(default)]
    preferred_size: Option<RawPreferredStreamSize>,
    #[serde(default)]
    preferred_frame_rate: Option<u8>,
    #[serde(default)]
    min_engine_version: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPreferredStreamSize {
    width: u16,
    height: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawSurface {
    id: String,
    slot: String,
    kind: String,
    size: String,
    placement: String,
    tone: String,
    icon: String,
    #[serde(default)]
    entrypoint: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawConnector {
    target: String,
    entrypoint: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawPermission {
    id: String,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    required: bool,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawSetting {
    key: String,
    title: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    options: Vec<RawSettingOption>,
    #[serde(default)]
    required: bool,
    /// Optional container environment variable this setting is injected as.
    #[serde(default)]
    env: Option<String>,
    /// Optional signed default value matching the declared type.
    #[serde(default)]
    default: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawSettingOption {
    value: String,
    label: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawRuntime {
    kind: String,
    #[serde(default)]
    services: Vec<RawService>,
    entrypoints: Vec<RawEntrypoint>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawService {
    id: String,
    image: String,
    #[serde(default)]
    service_kind: Option<String>,
    #[serde(default)]
    sharing: Option<String>,
    #[serde(default)]
    sharing_env: Option<RawSharingEnv>,
    #[serde(default)]
    min_version: Option<String>,
    #[serde(default)]
    fixed_version: Option<String>,
    #[serde(default)]
    environment: Vec<RawEnvironment>,
    #[serde(default)]
    volumes: Vec<RawVolume>,
    #[serde(default)]
    depends_on: Vec<String>,
    #[serde(default)]
    ports: Vec<RawPort>,
    #[serde(default)]
    capabilities: Vec<String>,
    #[serde(default)]
    devices: Vec<String>,
    #[serde(default)]
    sysctls: Vec<RawSysctl>,
    #[serde(default)]
    network: Option<String>,
    #[serde(default)]
    user: Option<String>,
    #[serde(default)]
    read_only_rootfs: Option<bool>,
    #[serde(default)]
    command: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawSharingEnv {
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    port: Option<String>,
    #[serde(default)]
    database: Option<String>,
    #[serde(default)]
    user: Option<String>,
    #[serde(default)]
    password: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawEnvironment {
    name: String,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    secret: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawVolume {
    name: String,
    path: String,
    #[serde(default)]
    read_only: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawPort {
    container: u16,
    host: u16,
    #[serde(default)]
    protocol: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawSysctl {
    name: String,
    value: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawEntrypoint {
    id: String,
    kind: String,
    /// Target path for `web-asset` and `container-artifact`; the HTTP path
    /// prefix for an `endpoint` with a port.
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    endpoint: Option<String>,
    /// The container service an endpoint belongs to.
    #[serde(default)]
    service: Option<String>,
    #[serde(default)]
    protocol: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    health: Option<String>,
    /// Target ABI for a `native-artifact` entrypoint.
    #[serde(default)]
    abi: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawFile {
    path: String,
    size: u64,
    sha256: String,
}

impl PackageManifest {
    /// Parses and validates manifest bytes. The bytes must be the exact bytes a
    /// signature is verified against.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, PackageManifestError> {
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Err(PackageManifestError::TooLarge);
        }

        let raw: RawManifest =
            serde_json::from_slice(bytes).map_err(PackageManifestError::Malformed)?;
        Self::from_raw(raw)
    }

    pub fn format_version(&self) -> u32 {
        self.format_version
    }

    pub fn publisher_id(&self) -> &PublisherId {
        &self.publisher_id
    }

    pub fn app(&self) -> &PackageAppManifest {
        &self.app
    }

    pub fn files(&self) -> &[PackageFile] {
        &self.files
    }

    /// Optional legacy/package-level app icon hint, preserved by the signer.
    pub fn icon(&self) -> Option<&str> {
        self.icon.as_deref()
    }

    pub fn icon_path(&self) -> Option<&str> {
        self.icon_path.as_deref()
    }

    pub fn store_icon(&self) -> Option<&str> {
        self.store_icon.as_deref()
    }

    pub fn store_icon_path(&self) -> Option<&str> {
        self.store_icon_path.as_deref()
    }

    /// Rebuilds the trusted core manifest used by the platform registration.
    pub fn to_app_manifest(&self) -> Result<AppManifest, PackageManifestError> {
        self.app.to_app_manifest(&self.publisher_id)
    }

    fn from_raw(raw: RawManifest) -> Result<Self, PackageManifestError> {
        if raw.format_version != FORMAT_VERSION {
            return Err(PackageManifestError::UnsupportedFormatVersion(
                raw.format_version,
            ));
        }

        let publisher_id = PublisherId::parse(raw.publisher_id)
            .map_err(|_| PackageManifestError::InvalidPublisherId)?;

        let icon = raw.icon;
        let icon_path = raw.icon_path;
        let store_icon = raw.store_icon;
        let store_icon_path = raw.store_icon_path;
        let app = PackageAppManifest::from_raw(raw.app)?;

        if raw.files.len() > MAX_FILES {
            return Err(PackageManifestError::TooManyFiles);
        }

        let mut paths = HashSet::new();
        let mut files = Vec::with_capacity(raw.files.len());
        let mut total_bytes = 0_u64;

        for file in raw.files {
            let path =
                PackagePath::parse(file.path).map_err(|_| PackageManifestError::InvalidFilePath)?;
            let sha256 =
                parse_sha256_hex(&file.sha256).ok_or(PackageManifestError::InvalidFileDigest)?;

            if file.size > MAX_FILE_BYTES {
                return Err(PackageManifestError::FileTooLarge);
            }

            total_bytes = total_bytes.saturating_add(file.size);
            if total_bytes > MAX_PACKAGE_BYTES {
                return Err(PackageManifestError::PackageTooLarge);
            }

            if !paths.insert(path.clone()) {
                return Err(PackageManifestError::DuplicateFile);
            }

            files.push(PackageFile {
                path,
                size: file.size,
                sha256,
            });
        }

        // Fail closed on a manifest that the core would reject, so a parsed
        // manifest is always installable in principle.
        app.to_app_manifest(&publisher_id)?;

        if app.runtime().has_services() && !files.is_empty() {
            return Err(PackageManifestError::ContainerServicesWithPayload);
        }

        Ok(Self {
            format_version: raw.format_version,
            publisher_id,
            app,
            icon,
            icon_path,
            store_icon,
            store_icon_path,
            files,
        })
    }
}

impl PackageAppManifest {
    pub fn app_id(&self) -> &AppId {
        &self.app_id
    }

    pub fn version(&self) -> &AppVersion {
        &self.version
    }

    pub fn display_name(&self) -> &str {
        &self.display_name
    }

    pub fn runtime(&self) -> &RuntimeDescriptor {
        &self.runtime
    }

    pub fn icon(&self) -> Option<&str> {
        self.icon.as_deref()
    }

    pub fn icon_path(&self) -> Option<&str> {
        self.icon_path.as_deref()
    }

    pub fn store_icon(&self) -> Option<&str> {
        self.store_icon.as_deref()
    }

    pub fn store_icon_path(&self) -> Option<&str> {
        self.store_icon_path.as_deref()
    }

    pub fn lifecycle(&self) -> RuntimeLifecycle {
        self.lifecycle
    }

    pub fn permissions(&self) -> &[PermissionRequest] {
        &self.permissions
    }

    pub fn provided_capabilities(&self) -> &[CapabilityId] {
        &self.provided_capabilities
    }

    pub fn connectors(&self) -> &[ConnectorDeclaration] {
        &self.connectors
    }

    pub fn service_provider(&self) -> Option<&rumahl_core::ServiceProvider> {
        self.service_provider.as_ref()
    }

    pub fn settings(&self) -> &[AppSettingDeclaration] {
        &self.settings
    }

    pub fn surfaces(&self) -> &[SurfaceDeclaration] {
        &self.surfaces
    }

    pub fn stream_presentation(&self) -> Option<&StreamPresentation> {
        self.stream_presentation.as_ref()
    }

    pub fn system(&self) -> Option<SystemAppKind> {
        self.system
    }

    pub fn distribution(&self) -> Option<&AppDistribution> {
        self.distribution.as_ref()
    }

    fn from_raw(raw: RawApp) -> Result<Self, PackageManifestError> {
        let app_id = AppId::parse(raw.app_id).map_err(|_| PackageManifestError::InvalidAppId)?;
        let version =
            AppVersion::parse(&raw.version).map_err(|_| PackageManifestError::InvalidVersion)?;

        let display_name = raw.display_name.trim().to_owned();
        if display_name.is_empty() {
            return Err(PackageManifestError::EmptyDisplayName);
        }
        if display_name.chars().count() > MAX_DISPLAY_NAME_CHARACTERS {
            return Err(PackageManifestError::DisplayNameTooLong);
        }
        let icon = raw.icon;
        let icon_path = raw.icon_path;
        let store_icon = raw.store_icon;
        let store_icon_path = raw.store_icon_path;

        let runtime = parse_runtime(raw.runtime)?;
        let service_provider = match raw.service {
            Some(service) => {
                let kind = RuntimeEntrypointId::parse(service.kind).map_err(|_| {
                    PackageManifestError::InvalidContainerServiceField(
                        "service provider kind is invalid",
                    )
                })?;
                let isolation = rumahl_core::ServiceIsolation::parse(&service.isolation).ok_or(
                    PackageManifestError::InvalidContainerServiceField(
                        "service provider isolation is invalid",
                    ),
                )?;
                Some(rumahl_core::ServiceProvider::new(kind, isolation))
            }
            None => None,
        };
        let system = raw
            .system
            .map(|kind| {
                SystemAppKind::parse(&kind).map_err(|_| PackageManifestError::InvalidSystemKind)
            })
            .transpose()?;
        let stream_presentation = raw
            .stream_presentation
            .map(|stream| parse_stream_presentation(stream, &runtime, system.is_some()))
            .transpose()?;
        let distribution = raw.distribution.map(parse_distribution).transpose()?;

        let lifecycle = match raw.lifecycle.as_deref() {
            None => RuntimeLifecycle::default(),
            Some(value) => {
                RuntimeLifecycle::parse(value).ok_or(PackageManifestError::InvalidLifecycle)?
            }
        };

        let mut permissions = Vec::with_capacity(raw.permissions.len());
        let mut permission_ids = HashSet::new();
        for permission in raw.permissions {
            let permission = parse_permission(permission)?;
            if !permission_ids.insert(permission.permission().clone()) {
                return Err(PackageManifestError::InvalidPermission);
            }
            permissions.push(permission);
        }

        let mut provided_capabilities = Vec::with_capacity(raw.provided_capabilities.len());
        let mut capability_ids = HashSet::new();
        for capability in raw.provided_capabilities {
            let capability = CapabilityId::parse(capability)
                .map_err(|_| PackageManifestError::InvalidCapability)?;
            if !capability_ids.insert(capability.clone()) {
                return Err(PackageManifestError::InvalidCapability);
            }
            provided_capabilities.push(capability);
        }

        let mut connectors = Vec::with_capacity(raw.connectors.len());
        for connector in raw.connectors {
            let target = ConnectorTarget::parse(connector.target)
                .map_err(|_| PackageManifestError::InvalidConnector)?;
            let entrypoint = RuntimeEntrypointId::parse(connector.entrypoint)
                .map_err(|_| PackageManifestError::InvalidConnector)?;
            connectors.push(ConnectorDeclaration::new(target, entrypoint));
        }

        let mut settings = Vec::with_capacity(raw.settings.len());
        let mut setting_keys = HashSet::new();
        for setting in raw.settings {
            let setting = parse_setting(setting)?;
            if !setting_keys.insert(setting.key().clone()) {
                return Err(PackageManifestError::InvalidSetting);
            }
            settings.push(setting);
        }

        let mut surfaces = Vec::with_capacity(raw.surfaces.len());
        let mut surface_ids = HashSet::new();
        for surface in raw.surfaces {
            let id = ContributionId::parse(&surface.id)
                .map_err(|_| PackageManifestError::InvalidSurface)?;
            if !surface_ids.insert(id.clone()) || surfaces.len() >= AppManifest::MAX_SURFACES {
                return Err(PackageManifestError::InvalidSurface);
            }
            let slot =
                SurfaceSlot::parse(&surface.slot).ok_or(PackageManifestError::InvalidSurface)?;
            let kind =
                SurfaceKind::parse(&surface.kind).ok_or(PackageManifestError::InvalidSurface)?;
            let size =
                SurfaceSize::parse(&surface.size).ok_or(PackageManifestError::InvalidSurface)?;
            let placement = SurfacePlacement::parse(&surface.placement)
                .ok_or(PackageManifestError::InvalidSurface)?;
            let tone =
                SurfaceTone::parse(&surface.tone).ok_or(PackageManifestError::InvalidSurface)?;
            let icon =
                SurfaceIcon::parse(&surface.icon).ok_or(PackageManifestError::InvalidSurface)?;
            let entrypoint = match surface.entrypoint {
                None => None,
                Some(value) => Some(
                    RuntimeEntrypointId::parse(value)
                        .map_err(|_| PackageManifestError::InvalidSurface)?,
                ),
            };
            surfaces.push(
                SurfaceDeclaration::new(id, slot, kind, size, placement, tone, icon)
                    .with_entrypoint(entrypoint),
            );
        }

        Ok(Self {
            app_id,
            version,
            display_name,
            runtime,
            lifecycle,
            permissions,
            provided_capabilities,
            connectors,
            settings,
            surfaces,
            stream_presentation,
            system,
            service_provider,
            distribution,
            icon,
            icon_path,
            store_icon,
            store_icon_path,
        })
    }

    fn to_app_manifest(
        &self,
        publisher_id: &PublisherId,
    ) -> Result<AppManifest, PackageManifestError> {
        let mut manifest = AppManifest::new(
            self.app_id.clone(),
            publisher_id.clone(),
            self.version,
            self.display_name.clone(),
            self.runtime.clone(),
        )
        .map_err(|_| PackageManifestError::InvalidAppManifest)?;
        manifest.set_lifecycle(self.lifecycle);
        for permission in &self.permissions {
            manifest
                .add_permission_request(permission.clone())
                .map_err(|_| PackageManifestError::InvalidPermission)?;
        }
        for capability in &self.provided_capabilities {
            manifest
                .add_provided_capability(capability.clone())
                .map_err(|_| PackageManifestError::InvalidCapability)?;
        }
        for connector in &self.connectors {
            manifest
                .add_connector(connector.clone())
                .map_err(|_| PackageManifestError::InvalidConnector)?;
        }
        for setting in &self.settings {
            manifest
                .add_setting(setting.clone())
                .map_err(|_| PackageManifestError::InvalidSetting)?;
        }
        for surface in &self.surfaces {
            manifest
                .add_surface(surface.clone())
                .map_err(|_| PackageManifestError::InvalidSurface)?;
        }
        if let Some(stream) = &self.stream_presentation {
            manifest
                .declare_stream_presentation(stream.clone())
                .map_err(|_| PackageManifestError::InvalidStreamPresentation)?;
        }
        if let Some(system) = self.system {
            manifest
                .declare_system_kind(system)
                .map_err(|_| PackageManifestError::InvalidSystemKind)?;
        }
        if let Some(provider) = &self.service_provider {
            manifest
                .declare_service_provider(provider.clone())
                .map_err(|_| PackageManifestError::InvalidAppManifest)?;
        }
        Ok(manifest)
    }
}

impl PackageFile {
    pub fn path(&self) -> &PackagePath {
        &self.path
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn sha256(&self) -> &[u8; 32] {
        &self.sha256
    }

    pub fn sha256_hex(&self) -> String {
        to_hex(&self.sha256)
    }
}

fn parse_setting(raw: RawSetting) -> Result<AppSettingDeclaration, PackageManifestError> {
    let key = AppSettingKey::parse(&raw.key).map_err(|_| PackageManifestError::InvalidSetting)?;

    let kind = match raw.kind.as_str() {
        "text" | "number" | "boolean" | "secret" => {
            if !raw.options.is_empty() {
                return Err(PackageManifestError::InvalidSetting);
            }
            match raw.kind.as_str() {
                "text" => AppSettingKind::Text,
                "number" => AppSettingKind::Number,
                "secret" => AppSettingKind::Secret,
                _ => AppSettingKind::Boolean,
            }
        }
        "select" => {
            if raw.options.is_empty() {
                return Err(PackageManifestError::InvalidSetting);
            }
            let mut options = Vec::with_capacity(raw.options.len());
            for option in raw.options {
                options.push(
                    AppSettingOption::new(option.value, option.label)
                        .map_err(|_| PackageManifestError::InvalidSetting)?,
                );
            }
            AppSettingKind::Select { options }
        }
        _ => return Err(PackageManifestError::InvalidSetting),
    };

    let mut declaration = AppSettingDeclaration::new(key, raw.title, kind)
        .map_err(|_| PackageManifestError::InvalidSetting)?;
    if let Some(description) = raw.description {
        declaration = declaration
            .with_description(description)
            .map_err(|_| PackageManifestError::InvalidSetting)?;
    }
    if raw.required {
        declaration = declaration.required();
    }
    if let Some(environment) = raw.env {
        let environment = ContainerEnvironmentName::parse(environment)
            .map_err(|_| PackageManifestError::InvalidSetting)?;
        declaration = declaration.with_environment(environment);
    }
    if let Some(default) = raw.default {
        let default = match declaration.kind() {
            AppSettingKind::Text => default
                .as_str()
                .map(|value| AppSettingDefault::Text(value.to_owned())),
            AppSettingKind::Number => default
                .as_f64()
                .map(|value| AppSettingDefault::Number(value.to_string())),
            AppSettingKind::Boolean => default.as_bool().map(AppSettingDefault::Boolean),
            AppSettingKind::Select { .. } => default
                .as_str()
                .map(|value| AppSettingDefault::Select(value.to_owned())),
            AppSettingKind::Secret => None,
        }
        .ok_or(PackageManifestError::InvalidSetting)?;
        declaration = declaration
            .with_default(default)
            .map_err(|_| PackageManifestError::InvalidSetting)?;
    }
    Ok(declaration)
}

fn parse_permission(raw: RawPermission) -> Result<PermissionRequest, PackageManifestError> {
    let permission =
        PermissionId::parse(raw.id).map_err(|_| PackageManifestError::InvalidPermission)?;
    let scope = match raw.scope.as_deref() {
        None | Some("user-own") => PermissionScope::UserOwn,
        Some("app-private") => PermissionScope::AppPrivate,
        Some("user-selected") => PermissionScope::UserSelected,
        Some("explicit") => PermissionScope::Explicit,
        Some("family-shared") => PermissionScope::FamilyShared,
        Some("system") => PermissionScope::System,
        Some(_) => return Err(PackageManifestError::InvalidPermission),
    };
    let reason = raw
        .reason
        .map(|reason| reason.trim().to_owned())
        .filter(|reason| !reason.is_empty());
    if reason
        .as_ref()
        .is_some_and(|reason| reason.chars().count() > 240)
    {
        return Err(PackageManifestError::InvalidPermission);
    }
    Ok(PermissionRequest::new(
        permission,
        scope,
        raw.required,
        reason,
    ))
}

fn parse_runtime(raw: RawRuntime) -> Result<RuntimeDescriptor, PackageManifestError> {
    let kind = parse_runtime_kind(&raw.kind)?;
    let mut descriptor = RuntimeDescriptor::new(kind);

    let has_services = !raw.services.is_empty();
    if has_services {
        if kind != RuntimeKind::Container {
            return Err(PackageManifestError::InvalidContainerServiceField(
                "services require a container runtime",
            ));
        }
        for service in raw.services {
            let service = parse_service(service)?;
            descriptor
                .add_service(service)
                .map_err(|error| match error {
                    rumahl_core::RuntimeDescriptorError::DuplicateService => {
                        PackageManifestError::DuplicateService
                    }
                    rumahl_core::RuntimeDescriptorError::InvalidService(error) => {
                        PackageManifestError::InvalidContainerService(error)
                    }
                    _ => PackageManifestError::InvalidContainerServiceField(
                        "container service is invalid",
                    ),
                })?;
        }
    }

    for entrypoint in raw.entrypoints {
        let entrypoint = parse_entrypoint(entrypoint, has_services)?;
        descriptor
            .add_entrypoint(entrypoint)
            .map_err(|error| match error {
                rumahl_core::RuntimeDescriptorError::DuplicateEntrypoint => {
                    PackageManifestError::DuplicateEntrypoint
                }
                rumahl_core::RuntimeDescriptorError::IncompatibleEntrypoint { .. } => {
                    PackageManifestError::InvalidRuntimeEntrypoint
                }
                _ => PackageManifestError::InvalidRuntimeEntrypoint,
            })?;
    }

    descriptor
        .validate_services()
        .map_err(|_| PackageManifestError::InvalidServiceEndpoint)?;

    Ok(descriptor)
}

fn parse_stream_presentation(
    raw: RawStreamPresentation,
    runtime: &RuntimeDescriptor,
    system: bool,
) -> Result<StreamPresentation, PackageManifestError> {
    let invalid = PackageManifestError::InvalidStreamPresentation;
    let id = RuntimeEntrypointId::parse(raw.app_entrypoint)
        .map_err(|_| PackageManifestError::InvalidStreamPresentation)?;
    if runtime.kind() == RuntimeKind::Upstream {
        // The rootfs installer resolves the actual binary from the signed
        // distribution; the stream still names a stable entrypoint.
        if id.as_str() != "main" {
            return Err(invalid);
        }
    } else {
        let expected = match runtime.kind() {
            RuntimeKind::Container => RuntimeEntrypointKind::ContainerArtifact,
            RuntimeKind::Native if system => RuntimeEntrypointKind::NativeArtifact,
            _ => return Err(invalid),
        };
        if !runtime
            .entrypoint(&id)
            .is_some_and(|entry| entry.kind() == expected)
        {
            return Err(invalid);
        }
    }
    let size = raw
        .preferred_size
        .map(|size| PreferredStreamSize::new(size.width, size.height))
        .transpose()
        .map_err(|_| PackageManifestError::InvalidStreamPresentation)?;
    let min_engine_version = raw
        .min_engine_version
        .map(|version| {
            AppVersion::parse(&version).map_err(|_| PackageManifestError::InvalidStreamPresentation)
        })
        .transpose()?;
    StreamPresentation::new(id, size, raw.preferred_frame_rate)
        .map(|stream| stream.with_min_engine_version(min_engine_version))
        .map_err(|_| PackageManifestError::InvalidStreamPresentation)
}

fn parse_service(raw: RawService) -> Result<ContainerService, PackageManifestError> {
    let id = RuntimeEntrypointId::parse(raw.id)
        .map_err(|_| PackageManifestError::InvalidContainerServiceId)?;
    let image = ContainerImageReference::parse(raw.image)
        .map_err(PackageManifestError::InvalidContainerImage)?;
    let mut service = ContainerService::new(id, image);

    let service_kind = raw
        .service_kind
        .map(|kind| {
            RuntimeEntrypointId::parse(kind).map_err(|_| {
                PackageManifestError::InvalidContainerServiceField("service kind is invalid")
            })
        })
        .transpose()?;
    let sharing = match raw.sharing.as_deref() {
        None => rumahl_core::ServiceSharing::Optional,
        Some(value) => rumahl_core::ServiceSharing::parse(value).ok_or(
            PackageManifestError::InvalidContainerServiceField("sharing mode is invalid"),
        )?,
    };
    let sharing_env = raw
        .sharing_env
        .map(|environment| {
            let name = |value: Option<String>| -> Result<_, PackageManifestError> {
                value
                    .map(ContainerEnvironmentName::parse)
                    .transpose()
                    .map_err(|_| {
                        PackageManifestError::InvalidContainerServiceField(
                            "sharing environment name is invalid",
                        )
                    })
            };
            Ok(rumahl_core::ServiceSharingEnv::new(
                name(environment.host)?,
                name(environment.port)?,
                name(environment.database)?,
                name(environment.user)?,
                name(environment.password)?,
            ))
        })
        .transpose()?;
    let min_version = raw
        .min_version
        .map(|version| {
            AppVersion::parse(&version).map_err(|_| {
                PackageManifestError::InvalidContainerServiceField(
                    "minimum service version is invalid",
                )
            })
        })
        .transpose()?;
    let fixed_version = raw
        .fixed_version
        .map(|version| {
            AppVersion::parse(&version).map_err(|_| {
                PackageManifestError::InvalidContainerServiceField(
                    "fixed service version is invalid",
                )
            })
        })
        .transpose()?;
    service = service
        .with_service_kind(service_kind)
        .with_sharing(sharing)
        .with_sharing_env(sharing_env)
        .with_min_version(min_version)
        .with_fixed_version(fixed_version);

    let mut environment = Vec::with_capacity(raw.environment.len());
    for entry in raw.environment {
        let value = match (entry.value, entry.secret) {
            (Some(value), None) => ContainerEnvironmentValue::Plain(value),
            (None, Some(secret)) => ContainerEnvironmentValue::Secret(
                RuntimeEntrypointId::parse(secret).map_err(|_| {
                    PackageManifestError::InvalidContainerServiceField("secret name is invalid")
                })?,
            ),
            _ => {
                return Err(PackageManifestError::InvalidContainerServiceField(
                    "environment entry must set exactly one of value or secret",
                ));
            }
        };
        environment.push(ContainerEnvironment::new(entry.name, value).map_err(|_| {
            PackageManifestError::InvalidContainerServiceField("environment entry is invalid")
        })?);
    }
    service = service.with_environment(environment);

    let mut volumes = Vec::with_capacity(raw.volumes.len());
    for volume in raw.volumes {
        let name = RuntimeEntrypointId::parse(volume.name).map_err(|_| {
            PackageManifestError::InvalidContainerServiceField("volume name is invalid")
        })?;
        let path = ContainerPath::parse(volume.path).map_err(|_| {
            PackageManifestError::InvalidContainerServiceField("volume path is invalid")
        })?;
        volumes.push(ContainerVolume::new(name, path, volume.read_only));
    }
    service = service.with_volumes(volumes);

    let mut dependencies = Vec::with_capacity(raw.depends_on.len());
    for dependency in raw.depends_on {
        dependencies.push(RuntimeEntrypointId::parse(dependency).map_err(|_| {
            PackageManifestError::InvalidContainerServiceField("dependency id is invalid")
        })?);
    }
    service = service.with_dependencies(dependencies);

    let mut ports = Vec::with_capacity(raw.ports.len());
    for port in raw.ports {
        let protocol = ContainerPortProtocol::parse(port.protocol.as_deref().unwrap_or("tcp"))
            .ok_or(PackageManifestError::InvalidContainerServiceField(
                "port protocol is invalid",
            ))?;
        ports.push(
            ContainerPort::new(port.container, port.host, protocol)
                .map_err(PackageManifestError::InvalidContainerService)?,
        );
    }
    service = service.with_ports(ports);

    let mut capabilities = Vec::with_capacity(raw.capabilities.len());
    for capability in raw.capabilities {
        capabilities.push(ContainerCapability::parse(&capability).ok_or(
            PackageManifestError::InvalidContainerServiceField("capability is not allowlisted"),
        )?);
    }
    service = service.with_capabilities(capabilities);

    let mut devices = Vec::with_capacity(raw.devices.len());
    for device in raw.devices {
        devices.push(ContainerDevice::parse(&device).ok_or(
            PackageManifestError::InvalidContainerServiceField("device is not allowlisted"),
        )?);
    }
    service = service.with_devices(devices);

    let mut sysctls = Vec::with_capacity(raw.sysctls.len());
    for sysctl in raw.sysctls {
        sysctls.push(ContainerSysctl::parse(&sysctl.name, &sysctl.value).ok_or(
            PackageManifestError::InvalidContainerServiceField("sysctl is not allowlisted"),
        )?);
    }
    service = service.with_sysctls(sysctls);

    if let Some(network) = raw.network {
        service = service.with_network(ContainerNetwork::parse(&network).ok_or(
            PackageManifestError::InvalidContainerServiceField("network mode is invalid"),
        )?);
    }
    if let Some(user) = raw.user {
        service = service.with_user(ContainerUser::parse(&user).ok_or(
            PackageManifestError::InvalidContainerServiceField("user mode is invalid"),
        )?);
    }
    if let Some(read_only) = raw.read_only_rootfs {
        service = service.with_read_only_rootfs(read_only);
    }
    service = service.with_command(raw.command);
    service
        .validate()
        .map_err(PackageManifestError::InvalidContainerService)?;
    Ok(service)
}

fn parse_runtime_kind(value: &str) -> Result<RuntimeKind, PackageManifestError> {
    match value {
        "web" => Ok(RuntimeKind::Web),
        "container" => Ok(RuntimeKind::Container),
        "native" => Ok(RuntimeKind::Native),
        "upstream" => Ok(RuntimeKind::Upstream),
        other => Err(PackageManifestError::InvalidRuntimeKind(other.to_owned())),
    }
}

fn valid_https_url(value: &str) -> bool {
    let value = value.trim();
    if value.len() > 2048 || value.chars().any(char::is_whitespace) || value.contains('#') {
        return false;
    }
    let Some(rest) = value.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?']).next().unwrap_or_default();
    !host.is_empty() && !host.contains('@') && !host.contains(':')
}

fn valid_package_name(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    value.len() <= 128
        && first.is_ascii_lowercase()
        && first.is_ascii_alphanumeric()
        && chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '+' | '.' | '-'))
}

fn parse_distribution(raw: RawDistribution) -> Result<AppDistribution, PackageManifestError> {
    let kind = DistributionKind::parse(&raw.kind)
        .ok_or_else(|| PackageManifestError::InvalidDistributionKind(raw.kind.clone()))?;
    let source = raw
        .source
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    if let Some(source) = &source
        && !valid_https_url(source)
    {
        return Err(PackageManifestError::InvalidDistributionUrl);
    }
    if matches!(
        kind,
        DistributionKind::Upstream | DistributionKind::External
    ) && source.is_none()
    {
        return Err(PackageManifestError::MissingDistributionSource);
    }
    let terms = raw
        .terms
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    if let Some(terms) = &terms
        && !valid_https_url(terms)
    {
        return Err(PackageManifestError::InvalidDistributionUrl);
    }
    let package = raw
        .package
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    if let Some(package) = &package
        && !valid_package_name(package)
    {
        return Err(PackageManifestError::InvalidDistributionPackage);
    }
    let key = raw
        .key
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    if let Some(key) = &key
        && !valid_https_url(key)
    {
        return Err(PackageManifestError::InvalidDistributionKey);
    }
    let key_fingerprint = raw
        .key_fingerprint
        .map(|value| value.trim().replace([' ', ':'], "").to_ascii_uppercase())
        .filter(|value| !value.is_empty());
    if let Some(fingerprint) = &key_fingerprint
        && !valid_fingerprint(fingerprint)
    {
        return Err(PackageManifestError::InvalidDistributionFingerprint);
    }
    let executable = raw
        .executable
        .map(|value| value.trim().trim_start_matches('/').to_owned())
        .filter(|value| !value.is_empty());
    if let Some(executable) = &executable
        && !valid_relative_path(executable)
    {
        return Err(PackageManifestError::InvalidDistributionExecutable);
    }
    Ok(AppDistribution {
        kind,
        redistribution: raw
            .redistribution
            .unwrap_or(kind == DistributionKind::Bundled),
        source,
        package,
        terms,
        key,
        key_fingerprint,
        executable,
    })
}

fn valid_fingerprint(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.chars().all(|c| c.is_ascii_hexdigit())
}

fn valid_relative_path(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 1024
        && !value.starts_with('/')
        && !value.contains('\0')
        && value
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

fn parse_entrypoint(
    raw: RawEntrypoint,
    has_services: bool,
) -> Result<RuntimeEntrypoint, PackageManifestError> {
    let id = RuntimeEntrypointId::parse(raw.id)
        .map_err(|_| PackageManifestError::InvalidEntrypointId)?;

    match raw.kind.as_str() {
        "web-asset" | "container-artifact" => {
            if raw.endpoint.is_some()
                || raw.service.is_some()
                || raw.protocol.is_some()
                || raw.port.is_some()
                || raw.health.is_some()
                || raw.abi.is_some()
            {
                return Err(PackageManifestError::UnexpectedEntrypointField);
            }
            let path = raw
                .path
                .ok_or(PackageManifestError::InvalidEntrypointPath)?;
            let path = PackagePath::parse(path)
                .map_err(|_| PackageManifestError::InvalidEntrypointPath)?;
            Ok(match raw.kind.as_str() {
                "web-asset" => RuntimeEntrypoint::web_asset(id, path),
                _ => RuntimeEntrypoint::container_artifact(id, path),
            })
        }
        "endpoint" => {
            if raw
                .protocol
                .as_deref()
                .is_some_and(|protocol| protocol.len() > 16)
            {
                return Err(PackageManifestError::UnexpectedEntrypointField);
            }
            let endpoint = raw
                .endpoint
                .ok_or(PackageManifestError::InvalidEndpointId)?;
            let endpoint = RuntimeEndpointId::parse(endpoint)
                .map_err(|_| PackageManifestError::InvalidEndpointId)?;
            if raw.abi.is_some() {
                return Err(PackageManifestError::UnexpectedEntrypointField);
            }
            let service = raw
                .service
                .map(RuntimeEntrypointId::parse)
                .transpose()
                .map_err(|_| PackageManifestError::InvalidServiceEndpoint)?;
            if has_services != service.is_some() {
                return Err(PackageManifestError::InvalidServiceEndpoint);
            }
            let Some(port) = raw.port else {
                // An endpoint without a port is an identity-only declaration
                // (for example an OIDC callback). HTTP metadata without a
                // port would be ambiguous.
                if raw.protocol.is_some() || raw.path.is_some() || raw.health.is_some() {
                    return Err(PackageManifestError::UnexpectedEntrypointField);
                }
                return Ok(match service {
                    Some(service) => RuntimeEntrypoint::service_endpoint(id, service, endpoint),
                    None => RuntimeEntrypoint::endpoint(id, endpoint),
                });
            };
            let protocol =
                ContainerEndpointProtocol::parse(raw.protocol.as_deref().unwrap_or("http"))
                    .map_err(PackageManifestError::InvalidContainerEndpoint)?;
            let http = ContainerHttpEndpoint::new(
                protocol,
                port,
                raw.path.as_deref().unwrap_or("/"),
                raw.health.as_deref(),
            )
            .map_err(PackageManifestError::InvalidContainerEndpoint)?;
            Ok(match service {
                Some(service) => {
                    RuntimeEntrypoint::container_endpoint_for_service(id, service, endpoint, http)
                }
                None => RuntimeEntrypoint::container_endpoint(id, endpoint, http),
            })
        }
        "native-artifact" => {
            if raw.endpoint.is_some()
                || raw.service.is_some()
                || raw.protocol.is_some()
                || raw.port.is_some()
                || raw.health.is_some()
            {
                return Err(PackageManifestError::UnexpectedEntrypointField);
            }
            let path = raw
                .path
                .ok_or(PackageManifestError::InvalidEntrypointPath)?;
            let path = PackagePath::parse(path)
                .map_err(|_| PackageManifestError::InvalidEntrypointPath)?;
            let artifact = match raw.abi {
                Some(abi) => NativeArtifact::new(path, abi)
                    .map_err(PackageManifestError::InvalidNativeArtifact)?,
                // Older signed system packages omit the ABI; run them on the
                // host architecture they were built for.
                None => NativeArtifact::from(path),
            };
            Ok(RuntimeEntrypoint::native_artifact(id, artifact))
        }
        other => Err(PackageManifestError::InvalidEntrypointKind(
            other.to_owned(),
        )),
    }
}

impl fmt::Display for PackageManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => write!(f, "package manifest exceeds the size limit"),
            Self::Malformed(error) => write!(f, "package manifest is malformed: {error}"),
            Self::UnsupportedFormatVersion(version) => {
                write!(f, "unsupported package manifest format version {version}")
            }
            Self::InvalidPublisherId => write!(f, "package manifest has an invalid publisher id"),
            Self::InvalidAppId => write!(f, "package manifest has an invalid app id"),
            Self::InvalidVersion => write!(f, "package manifest has an invalid app version"),
            Self::EmptyDisplayName => write!(f, "package manifest display name is empty"),
            Self::DisplayNameTooLong => write!(
                f,
                "package manifest display name exceeds {MAX_DISPLAY_NAME_CHARACTERS} characters"
            ),
            Self::InvalidRuntimeKind(kind) => {
                write!(f, "package manifest has an invalid runtime kind '{kind}'")
            }
            Self::InvalidDistributionKind(kind) => {
                write!(
                    f,
                    "package manifest has an invalid distribution kind '{kind}'"
                )
            }
            Self::InvalidDistributionUrl => {
                write!(f, "package manifest has an invalid distribution URL")
            }
            Self::InvalidDistributionPackage => {
                write!(
                    f,
                    "package manifest has an invalid distribution package name"
                )
            }
            Self::InvalidDistributionKey => {
                write!(f, "package manifest has an invalid distribution key URL")
            }
            Self::InvalidDistributionFingerprint => {
                write!(
                    f,
                    "package manifest has an invalid distribution key fingerprint"
                )
            }
            Self::InvalidDistributionExecutable => {
                write!(
                    f,
                    "package manifest has an invalid distribution executable path"
                )
            }
            Self::MissingDistributionSource => {
                write!(f, "package manifest distribution has no vendor source")
            }
            Self::DuplicateEntrypoint => {
                write!(f, "package manifest declares a duplicate entrypoint id")
            }
            Self::InvalidRuntimeEntrypoint => write!(
                f,
                "package manifest entrypoint is incompatible with its runtime"
            ),
            Self::InvalidEntrypointId => write!(f, "package manifest has an invalid entrypoint id"),
            Self::InvalidEntrypointKind(kind) => {
                write!(
                    f,
                    "package manifest has an invalid entrypoint kind '{kind}'"
                )
            }
            Self::UnexpectedEntrypointField => write!(
                f,
                "package manifest entrypoint sets a field unrelated to its kind"
            ),
            Self::InvalidEntrypointPath => {
                write!(f, "package manifest has an invalid entrypoint path")
            }
            Self::InvalidContainerEndpoint(error) => {
                write!(
                    f,
                    "package manifest has an invalid container endpoint: {error}"
                )
            }
            Self::InvalidNativeArtifact(error) => {
                write!(
                    f,
                    "package manifest has an invalid native artifact: {error}"
                )
            }
            Self::InvalidEndpointId => {
                write!(f, "package manifest has an invalid endpoint id")
            }
            Self::InvalidFilePath => write!(f, "package manifest has an invalid file path"),
            Self::InvalidFileDigest => {
                write!(f, "package manifest has an invalid file digest")
            }
            Self::DuplicateFile => write!(f, "package manifest declares a duplicate file path"),
            Self::TooManyFiles => {
                write!(f, "package manifest declares more than {MAX_FILES} files")
            }
            Self::FileTooLarge => write!(f, "package manifest declares an oversized file"),
            Self::PackageTooLarge => {
                write!(
                    f,
                    "package manifest declares more bytes than the package limit"
                )
            }
            Self::InvalidAppManifest => {
                write!(f, "package manifest cannot be converted to an app manifest")
            }
            Self::InvalidSetting => {
                write!(f, "package manifest declares an invalid app setting")
            }
            Self::InvalidLifecycle => {
                write!(f, "package manifest declares an unknown lifecycle")
            }
            Self::InvalidPermission => {
                write!(f, "package manifest declares an invalid permission")
            }
            Self::InvalidCapability => {
                write!(
                    f,
                    "package manifest declares an invalid provided capability"
                )
            }
            Self::InvalidConnector => {
                write!(f, "package manifest declares an invalid connector")
            }
            Self::InvalidSurface => {
                write!(f, "package manifest declares an invalid app surface")
            }
            Self::InvalidStreamPresentation => {
                write!(
                    f,
                    "package manifest declares an invalid stream presentation"
                )
            }
            Self::InvalidSystemKind => {
                write!(
                    f,
                    "package manifest declares an invalid system app or service kind"
                )
            }
            Self::InvalidContainerImage(error) => {
                write!(
                    f,
                    "package manifest declares an invalid container image: {error}"
                )
            }
            Self::InvalidContainerService(error) => {
                write!(
                    f,
                    "package manifest declares an invalid container service: {error}"
                )
            }
            Self::InvalidContainerServiceId => {
                write!(
                    f,
                    "package manifest declares an invalid container service id"
                )
            }
            Self::InvalidContainerServiceField(reason) => {
                write!(f, "package manifest container service is invalid: {reason}")
            }
            Self::InvalidServiceEndpoint => {
                write!(
                    f,
                    "package manifest container endpoint does not map to a declared service"
                )
            }
            Self::DuplicateService => {
                write!(
                    f,
                    "package manifest declares a duplicate container service id"
                )
            }
            Self::ContainerServicesWithPayload => write!(
                f,
                "registry container services must not declare payload files"
            ),
        }
    }
}

impl Error for PackageManifestError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Malformed(error) => Some(error),
            Self::InvalidContainerEndpoint(error) => Some(error),
            Self::InvalidNativeArtifact(error) => Some(error),
            Self::InvalidContainerImage(error) => Some(error),
            Self::InvalidContainerService(error) => Some(error),
            Self::TooLarge
            | Self::UnsupportedFormatVersion(_)
            | Self::InvalidPublisherId
            | Self::InvalidAppId
            | Self::InvalidVersion
            | Self::EmptyDisplayName
            | Self::DisplayNameTooLong
            | Self::InvalidRuntimeKind(_)
            | Self::InvalidDistributionKind(_)
            | Self::InvalidDistributionUrl
            | Self::InvalidDistributionPackage
            | Self::InvalidDistributionKey
            | Self::InvalidDistributionFingerprint
            | Self::InvalidDistributionExecutable
            | Self::MissingDistributionSource
            | Self::DuplicateEntrypoint
            | Self::InvalidRuntimeEntrypoint
            | Self::InvalidEntrypointId
            | Self::InvalidEntrypointKind(_)
            | Self::UnexpectedEntrypointField
            | Self::InvalidEntrypointPath
            | Self::InvalidEndpointId
            | Self::InvalidFilePath
            | Self::InvalidFileDigest
            | Self::DuplicateFile
            | Self::TooManyFiles
            | Self::FileTooLarge
            | Self::PackageTooLarge
            | Self::InvalidAppManifest
            | Self::InvalidSetting
            | Self::InvalidLifecycle
            | Self::InvalidPermission
            | Self::InvalidCapability
            | Self::InvalidConnector
            | Self::InvalidSurface
            | Self::InvalidStreamPresentation
            | Self::InvalidSystemKind
            | Self::InvalidContainerServiceId
            | Self::InvalidContainerServiceField(_)
            | Self::InvalidServiceEndpoint
            | Self::DuplicateService
            | Self::ContainerServicesWithPayload => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rumahl_core::{
        SurfaceIcon, SurfaceKind, SurfacePlacement, SurfaceSize, SurfaceSlot, SurfaceTone,
    };

    fn manifest_with_settings(settings: &str) -> String {
        format!(
            r#"{{"formatVersion":1,"publisherId":"com.rumahl","app":{{"appId":"com.rumahl.notes","version":"1.0.0","displayName":"Notes","runtime":{{"kind":"web","entrypoints":[{{"id":"main","kind":"web-asset","path":"index.html"}}]}},"settings":{settings}}},"files":[]}}"#
        )
    }

    fn stream_package(kind: &str, entrypoint: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "formatVersion": 1,
            "publisherId": "com.rumahl",
            "app": {
                "appId": "com.rumahl.stream-demo",
                "version": "1.0.0",
                "displayName": "Stream demo",
                "runtime": { "kind": kind, "entrypoints": [entrypoint] },
                "streamPresentation": {
                    "appEntrypoint": "desktop",
                    "preferredSize": { "width": 1280, "height": 720 },
                    "preferredFrameRate": 30
                }
            },
            "files": []
        })
    }

    fn from_test_json(value: &serde_json::Value) -> Result<PackageManifest, PackageManifestError> {
        PackageManifest::from_bytes(&serde_json::to_vec(value).unwrap())
    }

    fn stream_container_package() -> serde_json::Value {
        stream_package(
            "container",
            serde_json::json!({"id":"desktop","kind":"container-artifact","path":"runtime/desktop.json"}),
        )
    }

    #[test]
    fn signed_manifest_expresses_only_bounded_stream_preferences() {
        let value = stream_container_package();
        let package = from_test_json(&value).unwrap();
        let domain = package.to_app_manifest().unwrap();
        let stream = domain.stream_presentation().unwrap();
        assert_eq!(stream.app_entrypoint().as_str(), "desktop");
        let size = stream.preferred_size().unwrap();
        assert_eq!((size.width(), size.height()), (1280, 720));
        assert_eq!(stream.preferred_frame_rate(), Some(30));
        assert_eq!(
            domain
                .required_system_capabilities()
                .next()
                .unwrap()
                .as_str(),
            "com.rumahl.streaming.v1"
        );
    }

    #[test]
    fn stream_preferences_are_optional_and_legacy_packages_still_parse() {
        let mut value = stream_container_package();
        value["app"]["streamPresentation"] = serde_json::json!({"appEntrypoint":"desktop"});
        let app = from_test_json(&value).unwrap().to_app_manifest().unwrap();
        let stream = app.stream_presentation().unwrap();
        assert_eq!(stream.preferred_size(), None);
        assert_eq!(stream.preferred_frame_rate(), None);
        value["app"]
            .as_object_mut()
            .unwrap()
            .remove("streamPresentation");
        let app = from_test_json(&value).unwrap().to_app_manifest().unwrap();
        assert!(app.stream_presentation().is_none());
    }

    #[test]
    fn rejects_stream_requests_for_missing_or_incompatible_entrypoints() {
        let web = stream_package(
            "web",
            serde_json::json!({"id":"desktop","kind":"web-asset","path":"index.html"}),
        );
        let endpoint = stream_package(
            "container",
            serde_json::json!({"id":"desktop","kind":"endpoint","endpoint":"desktop"}),
        );
        let mut missing = stream_container_package();
        missing["app"]["streamPresentation"]["appEntrypoint"] = serde_json::json!("missing");
        for value in [web, endpoint, missing] {
            assert!(matches!(
                from_test_json(&value),
                Err(PackageManifestError::InvalidStreamPresentation)
            ));
        }
    }

    #[test]
    fn rejects_out_of_range_stream_preferences_and_transport_overrides() {
        let mut fps = stream_container_package();
        fps["app"]["streamPresentation"]["preferredFrameRate"] = serde_json::json!(121);
        let mut size = stream_container_package();
        size["app"]["streamPresentation"]["preferredSize"]["width"] = serde_json::json!(0);
        for value in [fps, size] {
            assert!(matches!(
                from_test_json(&value),
                Err(PackageManifestError::InvalidStreamPresentation)
            ));
        }
        for field in ["transport", "policy", "socket", "masterTokenFile"] {
            let mut value = stream_container_package();
            value["app"]["streamPresentation"][field] = serde_json::json!("not allowed");
            assert!(matches!(
                from_test_json(&value),
                Err(PackageManifestError::Malformed(_))
            ));
        }
    }

    #[test]
    fn parses_native_system_services_and_rejects_unknown_system_kinds() {
        let mut value = serde_json::json!({
            "formatVersion": 1,
            "publisherId": "com.rumahl",
            "app": {
                "appId": "com.rumahl.streaming",
                "version": "1.0.0",
                "displayName": "Streaming Engine",
                "runtime": { "kind": "native", "entrypoints": [
                    { "id": "engine", "kind": "native-artifact", "path": "runtime/engine" }
                ] },
                "lifecycle": "always-on",
                "system": "service",
                "providedCapabilities": ["com.rumahl.streaming.v1"]
            },
            "files": []
        });
        let package = from_test_json(&value).unwrap();
        assert_eq!(package.app().system(), Some(SystemAppKind::Service));
        let domain = package.to_app_manifest().unwrap();
        assert_eq!(domain.system_kind(), Some(SystemAppKind::Service));
        assert_eq!(domain.runtime().kind(), RuntimeKind::Native);

        value["app"]["system"] = serde_json::json!("daemon");
        assert!(matches!(
            from_test_json(&value),
            Err(PackageManifestError::InvalidSystemKind)
        ));
    }

    #[test]
    fn parses_stream_presentation_for_a_native_system_app() {
        let value = serde_json::json!({
            "formatVersion": 1,
            "publisherId": "com.rumahl",
            "app": {
                "appId": "com.rumahl.streamdemo",
                "version": "1.0.0",
                "displayName": "Stream Demo",
                "runtime": { "kind": "native", "entrypoints": [
                    { "id": "demo", "kind": "native-artifact", "path": "runtime/demo" }
                ] },
                "system": "app",
                "streamPresentation": {
                    "appEntrypoint": "demo",
                    "preferredSize": { "width": 1280, "height": 720 },
                    "preferredFrameRate": 30
                }
            },
            "files": []
        });
        let package = from_test_json(&value).unwrap();
        let domain = package.to_app_manifest().unwrap();
        assert_eq!(domain.system_kind(), Some(SystemAppKind::App));
        assert_eq!(domain.runtime().kind(), RuntimeKind::Native);
        assert!(domain.stream_presentation().is_some());
    }

    #[test]
    fn parses_typed_settings_into_the_app_manifest() {
        let bytes = manifest_with_settings(
            r#"[{"key":"server.url","title":"Server URL","description":"Backend endpoint","type":"text","required":true},{"key":"mode","title":"Mode","type":"select","options":[{"value":"fast","label":"Fast"},{"value":"safe","label":"Safe"}]},{"key":"retries","title":"Retries","type":"number"},{"key":"enabled","title":"Enabled","type":"boolean"},{"key":"server.token","title":"Access token","type":"secret","required":true}]"#,
        );
        let manifest = PackageManifest::from_bytes(bytes.as_bytes()).unwrap();
        assert_eq!(manifest.app().settings().len(), 5);

        let app = manifest.to_app_manifest().unwrap();
        let settings = app.settings();
        assert_eq!(settings[0].key().as_str(), "server.url");
        assert_eq!(settings[0].description(), Some("Backend endpoint"));
        assert!(settings[0].is_required());
        assert_eq!(settings[0].kind().as_str(), "text");
        assert_eq!(settings[1].kind().as_str(), "select");
        assert_eq!(settings[2].kind().as_str(), "number");
        assert_eq!(settings[3].kind().as_str(), "boolean");
        assert_eq!(settings[4].kind().as_str(), "secret");
        assert!(settings[4].is_required());
    }

    #[test]
    fn parses_setting_environment_mapping_and_defaults() {
        let bytes = manifest_with_settings(
            r#"[{"key":"accept_dns","title":"Accept DNS","type":"boolean","env":"TS_ACCEPT_DNS","default":true},{"key":"mode","title":"Mode","type":"select","env":"APP_MODE","options":[{"value":"fast","label":"Fast"},{"value":"safe","label":"Safe"}],"default":"safe"},{"key":"hostname","title":"Hostname","type":"text","env":"TS_HOSTNAME"},{"key":"retries","title":"Retries","type":"number","default":3}]"#,
        );
        let package = PackageManifest::from_bytes(bytes.as_bytes()).unwrap();
        let app = package.to_app_manifest().unwrap();
        assert_eq!(
            app.settings()[0].environment().unwrap().as_str(),
            "TS_ACCEPT_DNS"
        );
        assert_eq!(
            app.settings()[0].default_value(),
            Some(&AppSettingDefault::Boolean(true))
        );
        assert_eq!(
            app.settings()[1].environment().unwrap().as_str(),
            "APP_MODE"
        );
        assert_eq!(
            app.settings()[1].default_value(),
            Some(&AppSettingDefault::Select("safe".to_owned()))
        );
        assert_eq!(
            app.settings()[2].environment().unwrap().as_str(),
            "TS_HOSTNAME"
        );
        assert_eq!(
            app.settings()[3].default_value(),
            Some(&AppSettingDefault::Number("3".to_owned()))
        );
        for bad in [
            r#"[{"key":"a","title":"A","type":"boolean","env":"not-valid"}]"#,
            r#"[{"key":"a","title":"A","type":"boolean","env":"A_B","default":"yes"}]"#,
            r#"[{"key":"a","title":"A","type":"secret","env":"A_B","default":"x"}]"#,
            r#"[{"key":"a","title":"A","type":"select","env":"A_B","options":[{"value":"x","label":"X"}],"default":"y"}]"#,
        ] {
            assert!(PackageManifest::from_bytes(manifest_with_settings(bad).as_bytes()).is_err());
        }
    }

    #[test]
    fn rejects_unknown_setting_fields_and_bad_types() {
        let unknown =
            manifest_with_settings(r#"[{"key":"a","title":"A","type":"text","unexpected":true}]"#);
        assert!(PackageManifest::from_bytes(unknown.as_bytes()).is_err());

        let bad_type = manifest_with_settings(r#"[{"key":"a","title":"A","type":"date"}]"#);
        assert!(PackageManifest::from_bytes(bad_type.as_bytes()).is_err());

        let select_without_options =
            manifest_with_settings(r#"[{"key":"a","title":"A","type":"select"}]"#);
        assert!(PackageManifest::from_bytes(select_without_options.as_bytes()).is_err());

        let text_with_options = manifest_with_settings(
            r#"[{"key":"a","title":"A","type":"text","options":[{"value":"x","label":"X"}]}]"#,
        );
        assert!(PackageManifest::from_bytes(text_with_options.as_bytes()).is_err());
    }

    #[test]
    fn settings_stay_optional_for_existing_packages() {
        let bytes = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.notes","version":"1.0.0","displayName":"Notes","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"index.html"}]}},"files":[]}"#;
        let manifest = PackageManifest::from_bytes(bytes.as_bytes()).unwrap();
        assert!(manifest.app().settings().is_empty());
        assert!(manifest.to_app_manifest().unwrap().settings().is_empty());
    }

    #[test]
    fn parses_lifecycle_and_permissions_into_the_app_manifest() {
        let bytes = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.cloud","version":"1.0.0","displayName":"Cloud","runtime":{"kind":"container","entrypoints":[{"id":"main","kind":"container-artifact","path":"image.tar"}]},"lifecycle":"always-on","permissions":[{"id":"com.rumahl.os.window","scope":"user-own","required":true,"reason":"Control its window"}]},"files":[]}"#;
        let manifest = PackageManifest::from_bytes(bytes.as_bytes()).unwrap();
        assert_eq!(manifest.app().lifecycle(), RuntimeLifecycle::AlwaysOn);
        let app = manifest.to_app_manifest().unwrap();
        assert_eq!(app.lifecycle(), RuntimeLifecycle::AlwaysOn);
        assert_eq!(app.permission_requests().len(), 1);
        assert_eq!(
            app.permission_requests()[0].permission().as_str(),
            "com.rumahl.os.window"
        );
    }

    #[test]
    fn lifecycle_and_permissions_default_and_fail_closed() {
        let default_bytes = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.notes","version":"1.0.0","displayName":"Notes","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"index.html"}]}},"files":[]}"#;
        let app = PackageManifest::from_bytes(default_bytes.as_bytes())
            .unwrap()
            .to_app_manifest()
            .unwrap();
        assert_eq!(app.lifecycle(), RuntimeLifecycle::OnDemand);
        assert!(app.permission_requests().is_empty());

        let bad_lifecycle = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.notes","version":"1.0.0","displayName":"Notes","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"index.html"}]},"lifecycle":"sometimes"},"files":[]}"#;
        assert!(PackageManifest::from_bytes(bad_lifecycle.as_bytes()).is_err());

        let bad_permission = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.notes","version":"1.0.0","displayName":"Notes","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"index.html"}]},"permissions":[{"id":"nope"}]},"files":[]}"#;
        assert!(PackageManifest::from_bytes(bad_permission.as_bytes()).is_err());
    }

    #[test]
    fn parses_a_native_artifact_and_requires_a_target_abi() {
        let bytes = r#"{"formatVersion":1,"publisherId":"com.example","app":{"appId":"com.example.native","version":"1.0.0","displayName":"Native","runtime":{"kind":"native","entrypoints":[{"id":"main","kind":"native-artifact","path":"runtime/app","abi":"x86_64-unknown-linux-gnu"}]}},"files":[]}"#;
        let app = PackageManifest::from_bytes(bytes.as_bytes())
            .unwrap()
            .to_app_manifest()
            .unwrap();
        let artifact = app.runtime().entrypoints()[0]
            .target()
            .native_artifact()
            .unwrap();
        assert_eq!(artifact.path().as_str(), "runtime/app");
        assert_eq!(artifact.abi(), "x86_64-unknown-linux-gnu");

        // Older signed packages omit the ABI; they run on the host target.
        let legacy = r#"{"formatVersion":1,"publisherId":"com.example","app":{"appId":"com.example.native","version":"1.0.0","displayName":"Native","runtime":{"kind":"native","entrypoints":[{"id":"main","kind":"native-artifact","path":"runtime/app"}]}},"files":[]}"#;
        let legacy = PackageManifest::from_bytes(legacy.as_bytes()).unwrap();
        let abi = legacy.app().runtime().entrypoints()[0]
            .target()
            .native_artifact()
            .unwrap()
            .abi();
        assert!(rumahl_core::native_abi_matches_host(abi));
        for entrypoint in [
            r#"{"id":"main","kind":"native-artifact","path":"runtime/app","abi":"X86_64"}"#,
            r#"{"id":"main","kind":"native-artifact","path":"runtime/app","abi":"x86_64-unknown-linux-gnu","port":8080}"#,
        ] {
            let bytes = format!(
                r#"{{"formatVersion":1,"publisherId":"com.example","app":{{"appId":"com.example.native","version":"1.0.0","displayName":"Native","runtime":{{"kind":"native","entrypoints":[{entrypoint}]}}}},"files":[]}}"#
            );
            assert!(PackageManifest::from_bytes(bytes.as_bytes()).is_err());
        }
    }

    #[test]
    fn parses_a_container_http_endpoint_into_the_app_manifest() {
        let bytes = r#"{"formatVersion":1,"publisherId":"org.jellyfin","app":{"appId":"org.jellyfin.server","version":"1.0.0","displayName":"Jellyfin","runtime":{"kind":"container","entrypoints":[{"id":"service","kind":"container-artifact","path":"runtime/server.oci"},{"id":"main","kind":"endpoint","endpoint":"web","protocol":"http","port":8096,"path":"/","health":"/health"}]}},"files":[]}"#;
        let app = PackageManifest::from_bytes(bytes.as_bytes())
            .unwrap()
            .to_app_manifest()
            .unwrap();
        let (id, http) = app.runtime().container_http_endpoint().unwrap();
        assert_eq!(id.as_str(), "main");
        assert_eq!(http.protocol(), ContainerEndpointProtocol::Http);
        assert_eq!(http.port(), 8096);
        assert_eq!(http.path(), "/");
        assert_eq!(http.health_path(), Some("/health"));
    }

    #[test]
    fn parses_a_registry_container_service_and_its_http_endpoint() {
        let bytes = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"io.home-assistant.app","version":"2026.12.2","displayName":"Home Assistant","runtime":{"kind":"container","services":[{"id":"main","image":"ghcr.io/home-assistant/home-assistant@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","environment":[{"name":"TZ","value":"UTC"}],"volumes":[{"name":"config","path":"/config"}],"user":"image","readOnlyRootfs":false}],"entrypoints":[{"id":"main","kind":"endpoint","service":"main","endpoint":"web","protocol":"http","port":8123,"path":"/","health":"/"}]},"lifecycle":"always-on","permissions":[{"id":"com.rumahl.os.network","scope":"user-selected","required":true,"reason":"Connect to devices"}]},"files":[]}"#;
        let package = PackageManifest::from_bytes(bytes.as_bytes()).unwrap();
        let runtime = package.app().runtime();
        assert_eq!(runtime.services().len(), 1);
        let service = &runtime.services()[0];
        assert_eq!(service.id().as_str(), "main");
        assert_eq!(
            service.image().as_str(),
            "ghcr.io/home-assistant/home-assistant@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        );
        assert_eq!(service.user().as_str(), "image");
        assert!(!service.read_only_rootfs());
        let (endpoint, http) = runtime.container_http_endpoint().unwrap();
        assert_eq!(endpoint.as_str(), "main");
        assert_eq!(http.port(), 8123);
        assert_eq!(http.path(), "/");
        assert_eq!(http.health_path(), Some("/"));
        let manifest = package.to_app_manifest().unwrap();
        assert_eq!(manifest.lifecycle(), RuntimeLifecycle::AlwaysOn);
    }

    #[test]
    fn accepts_artwork_hints_at_app_and_package_level() {
        let bytes = br#"{"formatVersion":1,"publisherId":"com.example","app":{"appId":"com.example.notes","version":"1.0.0","displayName":"Notes","icon":"data:image/png;base64,AAAA","iconPath":"assets/app.png","storeIcon":"data:image/png;base64,BBBB","storeIconPath":"assets/store.png","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"index.html"}]}},"icon":"data:image/svg+xml;base64,CCCC","iconPath":"assets/icon.svg","storeIcon":"data:image/png;base64,DDDD","storeIconPath":"assets/store-icon.png","files":[]}"#;
        let manifest = PackageManifest::from_bytes(bytes).unwrap();
        assert_eq!(manifest.app().icon(), Some("data:image/png;base64,AAAA"));
        assert_eq!(manifest.app().icon_path(), Some("assets/app.png"));
        assert_eq!(
            manifest.app().store_icon(),
            Some("data:image/png;base64,BBBB")
        );
        assert_eq!(manifest.app().store_icon_path(), Some("assets/store.png"));
        assert_eq!(manifest.icon(), Some("data:image/svg+xml;base64,CCCC"));
        assert_eq!(manifest.icon_path(), Some("assets/icon.svg"));
        assert_eq!(manifest.store_icon(), Some("data:image/png;base64,DDDD"));
        assert_eq!(manifest.store_icon_path(), Some("assets/store-icon.png"));
        assert!(manifest.to_app_manifest().is_ok());
    }

    #[test]
    fn accepts_shared_service_metadata_from_the_official_store() {
        let bytes = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"service.mariadb","version":"11.8.10","displayName":"MariaDB","runtime":{"kind":"container","services":[{"id":"database","serviceKind":"mariadb","sharing":"optional","minVersion":"10.0.0","fixedVersion":"11.8.10","image":"docker.io/library/mariadb@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","environment":[{"name":"MARIADB_ROOT_PASSWORD","secret":"admin-password"}],"volumes":[{"name":"data","path":"/var/lib/mysql"}],"user":"image","readOnlyRootfs":false}],"entrypoints":[]},"service":{"kind":"mariadb","isolation":"database"},"lifecycle":"always-on","permissions":[]},"files":[]}"#;
        let manifest = PackageManifest::from_bytes(bytes.as_bytes()).unwrap();
        assert_eq!(manifest.app().runtime().services().len(), 1);
        assert_eq!(manifest.app().lifecycle(), RuntimeLifecycle::AlwaysOn);
        let service = &manifest.app().runtime().services()[0];
        assert_eq!(
            service.service_kind().map(|kind| kind.as_str()),
            Some("mariadb")
        );
        assert_eq!(service.sharing(), rumahl_core::ServiceSharing::Optional);
        assert_eq!(service.min_version(), Some(&AppVersion::new(10, 0, 0)));
        assert_eq!(service.fixed_version(), Some(&AppVersion::new(11, 8, 10)));
        let core = manifest.to_app_manifest().unwrap();
        let provider = core.service_provider().unwrap();
        assert_eq!(provider.kind().as_str(), "mariadb");
        assert_eq!(
            provider.isolation(),
            rumahl_core::ServiceIsolation::Database
        );
    }

    #[test]
    fn legacy_container_endpoint_without_a_port_still_parses() {
        let bytes = r#"{"formatVersion":1,"publisherId":"org.jellyfin","app":{"appId":"org.jellyfin.server","version":"1.0.0","displayName":"Jellyfin","runtime":{"kind":"container","entrypoints":[{"id":"service","kind":"container-artifact","path":"runtime/server.oci"},{"id":"main","kind":"endpoint","endpoint":"web"}]}},"files":[]}"#;
        let app = PackageManifest::from_bytes(bytes.as_bytes())
            .unwrap()
            .to_app_manifest()
            .unwrap();
        assert!(app.runtime().container_http_endpoint().is_none());
    }

    #[test]
    fn rejects_partial_or_invalid_container_endpoint_metadata() {
        for runtime in [
            // HTTP metadata without a port.
            r#"{"kind":"container","entrypoints":[{"id":"service","kind":"container-artifact","path":"runtime/server.oci"},{"id":"main","kind":"endpoint","endpoint":"web","path":"/"}]}"#,
            // Zero port.
            r#"{"kind":"container","entrypoints":[{"id":"service","kind":"container-artifact","path":"runtime/server.oci"},{"id":"main","kind":"endpoint","endpoint":"web","port":0}]}"#,
            // Unknown protocol.
            r#"{"kind":"container","entrypoints":[{"id":"service","kind":"container-artifact","path":"runtime/server.oci"},{"id":"main","kind":"endpoint","endpoint":"web","protocol":"https","port":443}]}"#,
            // Relative path.
            r#"{"kind":"container","entrypoints":[{"id":"service","kind":"container-artifact","path":"runtime/server.oci"},{"id":"main","kind":"endpoint","endpoint":"web","port":8080,"path":"app"}]}"#,
            // HTTP fields on a web asset.
            r#"{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"index.html","port":8080}]}"#,
        ] {
            let bytes = format!(
                r#"{{"formatVersion":1,"publisherId":"com.rumahl","app":{{"appId":"com.rumahl.notes","version":"1.0.0","displayName":"Notes","runtime":{runtime}}},"files":[]}}"#
            );
            assert!(
                PackageManifest::from_bytes(bytes.as_bytes()).is_err(),
                "{runtime} must be rejected"
            );
        }
    }

    #[test]
    fn parses_connectors_into_the_app_manifest() {
        let bytes = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.bridge","version":"1.0.0","displayName":"Bridge","runtime":{"kind":"container","entrypoints":[{"id":"main","kind":"container-artifact","path":"image.tar"}]},"connectors":[{"target":"nextcloud","entrypoint":"main"}]},"files":[]}"#;
        let app = PackageManifest::from_bytes(bytes.as_bytes())
            .unwrap()
            .to_app_manifest()
            .unwrap();
        assert_eq!(app.connectors().len(), 1);
        assert_eq!(app.connectors()[0].target().as_str(), "nextcloud");
        assert_eq!(app.connectors()[0].entrypoint().as_str(), "main");

        let bad_target = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.bridge","version":"1.0.0","displayName":"Bridge","runtime":{"kind":"container","entrypoints":[{"id":"main","kind":"container-artifact","path":"image.tar"}]},"connectors":[{"target":"Nextcloud","entrypoint":"main"}]},"files":[]}"#;
        assert!(PackageManifest::from_bytes(bad_target.as_bytes()).is_err());
    }

    #[test]
    fn parses_provided_capabilities_into_the_app_manifest() {
        let bytes = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.files","version":"1.0.0","displayName":"Files","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"index.html"}]},"providedCapabilities":["rumahl.files.preview","com.rumahl.files.search"]},"files":[]}"#;
        let app = PackageManifest::from_bytes(bytes.as_bytes())
            .unwrap()
            .to_app_manifest()
            .unwrap();
        assert_eq!(app.provided_capabilities().len(), 2);
        assert_eq!(
            app.provided_capabilities()[0].as_str(),
            "rumahl.files.preview"
        );

        let duplicate = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.files","version":"1.0.0","displayName":"Files","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"index.html"}]},"providedCapabilities":["rumahl.files.preview","rumahl.files.preview"]},"files":[]}"#;
        assert!(PackageManifest::from_bytes(duplicate.as_bytes()).is_err());

        let bad = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.files","version":"1.0.0","displayName":"Files","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"index.html"}]},"providedCapabilities":["nope"]},"files":[]}"#;
        assert!(PackageManifest::from_bytes(bad.as_bytes()).is_err());
    }
    #[test]
    fn parses_surfaces_into_the_app_manifest() {
        let bytes = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.clock","version":"1.0.0","displayName":"Clock","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"index.html"}]},"surfaces":[{"id":"com.rumahl.clock.desktop","slot":"both","kind":"companion","size":"medium","placement":"bottom-right","tone":"accent","icon":"pulse","entrypoint":"main"}]},"files":[]}"#;
        let manifest = PackageManifest::from_bytes(bytes.as_bytes()).unwrap();
        assert_eq!(manifest.app().surfaces().len(), 1);
        let app = manifest.to_app_manifest().unwrap();
        assert_eq!(app.surfaces().len(), 1);
        let surface = &app.surfaces()[0];
        assert_eq!(surface.id().as_str(), "com.rumahl.clock.desktop");
        assert_eq!(surface.slot(), SurfaceSlot::Both);
        assert_eq!(surface.kind(), SurfaceKind::Companion);
        assert_eq!(surface.size(), SurfaceSize::Medium);
        assert_eq!(surface.placement(), SurfacePlacement::BottomRight);
        assert_eq!(surface.tone(), SurfaceTone::Accent);
        assert_eq!(surface.icon(), SurfaceIcon::Pulse);
        assert_eq!(
            surface.entrypoint().map(|value| value.as_str()),
            Some("main")
        );
    }

    #[test]
    fn parses_optional_surface_entrypoints() {
        let missing = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.clock","version":"1.0.0","displayName":"Clock","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"index.html"}]},"surfaces":[{"id":"com.rumahl.clock.desktop","slot":"both","kind":"companion","size":"medium","placement":"bottom-right","tone":"accent","icon":"pulse","entrypoint":"overlay"}]},"files":[]}"#;
        let manifest = PackageManifest::from_bytes(missing.as_bytes()).unwrap();
        assert!(manifest.to_app_manifest().is_ok());

        let malformed = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.clock","version":"1.0.0","displayName":"Clock","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"index.html"}]},"surfaces":[{"id":"com.rumahl.clock.desktop","slot":"both","kind":"companion","size":"medium","placement":"bottom-right","tone":"accent","icon":"pulse","entrypoint":"Bad Entry"}]},"files":[]}"#;
        assert!(PackageManifest::from_bytes(malformed.as_bytes()).is_err());
    }

    #[test]
    fn parses_signed_upstream_distribution() {
        let bytes = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.chrome","version":"1.0.0","displayName":"Chrome","runtime":{"kind":"container","entrypoints":[{"id":"main","kind":"container-artifact","path":"runtime/image.oci"}]},"distribution":{"type":"upstream","redistribution":false,"source":"https://dl.google.com/linux/chrome/deb/","package":"google-chrome-stable","terms":"https://www.google.com/chrome/terms/","key":"https://dl.google.com/linux/linux_signing_key.pub","keyFingerprint":"EB4C 1BFD 4F04 2F6D DDCC EC91 7721 F63B D38B 4796","executable":"opt/google/chrome/google-chrome"}},"files":[]}"#;
        let manifest = PackageManifest::from_bytes(bytes.as_bytes()).unwrap();
        let distribution = manifest.app().distribution().unwrap();
        assert_eq!(distribution.kind(), DistributionKind::Upstream);
        assert!(!distribution.redistribution());
        assert_eq!(
            distribution.source(),
            Some("https://dl.google.com/linux/chrome/deb/")
        );
        assert_eq!(distribution.package(), Some("google-chrome-stable"));
        assert_eq!(
            distribution.key_fingerprint(),
            Some("EB4C1BFD4F042F6DDDCCEC917721F63BD38B4796")
        );
        assert_eq!(
            distribution.executable(),
            Some("opt/google/chrome/google-chrome")
        );
    }

    #[test]
    fn rejects_insecure_or_incomplete_distribution_metadata() {
        let base = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.chrome","version":"1.0.0","displayName":"Chrome","runtime":{"kind":"container","entrypoints":[{"id":"main","kind":"container-artifact","path":"runtime/image.oci"}]},"distribution":DIST},"files":[]}"#;
        for distribution in [
            r#"{"type":"upstream"}"#,
            r#"{"type":"upstream","source":"http://vendor.example/package"}"#,
            r#"{"type":"bundled","source":"https://vendor.example/package","package":"Bad Package"}"#,
            r#"{"type":"upstream","source":"https://vendor.example/package","key":"http://vendor.example/key"}"#,
            r#"{"type":"upstream","source":"https://vendor.example/package","keyFingerprint":"not-a-fingerprint"}"#,
            r#"{"type":"upstream","source":"https://vendor.example/package","executable":"../bin/browser"}"#,
            r#"{"type":"mystery","source":"https://vendor.example/package"}"#,
        ] {
            let bytes = base.replace("DIST", distribution);
            assert!(
                PackageManifest::from_bytes(bytes.as_bytes()).is_err(),
                "{distribution}"
            );
        }
        let bundled = base.replace("DIST", r#"{"type":"bundled","redistribution":true}"#);
        let manifest = PackageManifest::from_bytes(bundled.as_bytes()).unwrap();
        assert_eq!(
            manifest.app().distribution().unwrap().kind(),
            DistributionKind::Bundled
        );
    }

    #[test]
    fn rejects_invalid_or_duplicate_surfaces() {
        let invalid = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.clock","version":"1.0.0","displayName":"Clock","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"index.html"}]},"surfaces":[{"id":"com.rumahl.clock.desktop","slot":"somewhere","kind":"companion","size":"medium","placement":"bottom-right","tone":"accent","icon":"pulse"}]},"files":[]}"#;
        assert!(PackageManifest::from_bytes(invalid.as_bytes()).is_err());

        let duplicate = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.clock","version":"1.0.0","displayName":"Clock","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"index.html"}]},"surfaces":[{"id":"com.rumahl.clock.desktop","slot":"both","kind":"companion","size":"medium","placement":"bottom-right","tone":"accent","icon":"pulse"},{"id":"com.rumahl.clock.desktop","slot":"both","kind":"badge","size":"small","placement":"top-left","tone":"mint","icon":"dot"}]},"files":[]}"#;
        assert!(PackageManifest::from_bytes(duplicate.as_bytes()).is_err());
    }
}
