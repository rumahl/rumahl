use std::collections::HashSet;
use std::error::Error;
use std::fmt;

use rumahl_core::{
    AppId, AppManifest, AppSettingDeclaration, AppSettingKey, AppSettingKind, AppSettingOption,
    AppVersion, CapabilityId, ConnectorDeclaration, ConnectorTarget, ContainerCapability,
    ContainerDevice, ContainerEndpointProtocol, ContainerEnvironment, ContainerEnvironmentName,
    ContainerEnvironmentValue, ContainerHttpEndpoint, ContainerHttpEndpointError,
    ContainerImageReference, ContainerNetwork, ContainerPath, ContainerPort, ContainerPortProtocol,
    ContainerService, ContainerServiceError, ContainerSharing, ContainerSharingEnv,
    ContainerSysctl, ContainerUser, ContainerVolume, ContributionId, NativeArtifact,
    NativeArtifactError, PackagePath, PermissionId, PermissionRequest, PermissionScope,
    PublisherId, RuntimeDescriptor, RuntimeEndpointId, RuntimeEntrypoint, RuntimeEntrypointId,
    RuntimeKind, RuntimeLifecycle, ServiceIsolation, ServiceProvider, SurfaceDeclaration,
    SurfaceIcon, SurfaceKind, SurfacePlacement, SurfaceSize, SurfaceSlot, SurfaceTone,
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
    files: Vec<PackageFile>,
}

/// The application identity and runtime declared by a package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageAppManifest {
    app_id: AppId,
    version: AppVersion,
    display_name: String,
    runtime: RuntimeDescriptor,
    service: Option<PackageServiceProvider>,
    lifecycle: RuntimeLifecycle,
    permissions: Vec<PermissionRequest>,
    provided_capabilities: Vec<CapabilityId>,
    connectors: Vec<ConnectorDeclaration>,
    settings: Vec<AppSettingDeclaration>,
    surfaces: Vec<SurfaceDeclaration>,
}

/// The signed identity of a standalone service package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageServiceProvider {
    kind: RuntimeEntrypointId,
    isolation: PackageServiceIsolation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageServiceIsolation {
    Database,
    Keyspace,
}

impl PackageServiceIsolation {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "database" => Some(Self::Database),
            "keyspace" => Some(Self::Keyspace),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Database => "database",
            Self::Keyspace => "keyspace",
        }
    }
}

impl PackageServiceProvider {
    pub fn kind(&self) -> &RuntimeEntrypointId {
        &self.kind
    }

    pub fn isolation(&self) -> PackageServiceIsolation {
        self.isolation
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
    InvalidContainerImage(rumahl_core::ContainerImageReferenceError),
    InvalidContainerService(ContainerServiceError),
    InvalidContainerServiceId,
    InvalidContainerServiceField(&'static str),
    InvalidServiceEndpoint,
    InvalidServiceProvider,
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
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawApp {
    app_id: String,
    version: String,
    display_name: String,
    runtime: RawRuntime,
    #[serde(default)]
    service: Option<RawServiceProvider>,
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
struct RawServiceProvider {
    kind: String,
    isolation: String,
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

    pub fn service(&self) -> Option<&PackageServiceProvider> {
        self.service.as_ref()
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

    pub fn settings(&self) -> &[AppSettingDeclaration] {
        &self.settings
    }

    pub fn surfaces(&self) -> &[SurfaceDeclaration] {
        &self.surfaces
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

        let runtime = parse_runtime(raw.runtime)?;
        let service = match raw.service {
            None => None,
            Some(raw_service) => {
                let provider = parse_service_provider(raw_service)?;
                if !runtime
                    .services()
                    .iter()
                    .any(|service| service.service_kind() == Some(provider.kind()))
                {
                    return Err(PackageManifestError::InvalidServiceProvider);
                }
                Some(provider)
            }
        };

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
            service,
            lifecycle,
            permissions,
            provided_capabilities,
            connectors,
            settings,
            surfaces,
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
        if let Some(service) = &self.service {
            manifest
                .set_service_provider(ServiceProvider::new(
                    service.kind.clone(),
                    match service.isolation {
                        PackageServiceIsolation::Database => ServiceIsolation::Database,
                        PackageServiceIsolation::Keyspace => ServiceIsolation::Keyspace,
                    },
                ))
                .map_err(|_| PackageManifestError::InvalidServiceProvider)?;
        }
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

fn parse_service_provider(
    raw: RawServiceProvider,
) -> Result<PackageServiceProvider, PackageManifestError> {
    let kind = RuntimeEntrypointId::parse(raw.kind)
        .map_err(|_| PackageManifestError::InvalidServiceProvider)?;
    let isolation = PackageServiceIsolation::parse(&raw.isolation)
        .ok_or(PackageManifestError::InvalidServiceProvider)?;
    Ok(PackageServiceProvider { kind, isolation })
}

fn inferred_service_kind(image: &str) -> Option<&'static str> {
    let repository = image.split('@').next().unwrap_or(image);
    match repository {
        "docker.io/library/postgres" | "postgres" => Some("postgresql"),
        "docker.io/valkey/valkey" | "valkey/valkey" => Some("valkey"),
        "docker.io/library/redis" | "redis" => Some("redis"),
        "docker.io/library/mariadb" | "mariadb" => Some("mariadb"),
        "docker.io/library/mysql" | "mysql" => Some("mysql"),
        "docker.io/library/rabbitmq" | "rabbitmq" => Some("rabbitmq"),
        "docker.io/library/memcached" | "memcached" => Some("memcached"),
        "quay.io/minio/minio" | "minio/minio" => Some("minio"),
        _ => None,
    }
}

fn parse_service(raw: RawService) -> Result<ContainerService, PackageManifestError> {
    let id = RuntimeEntrypointId::parse(raw.id)
        .map_err(|_| PackageManifestError::InvalidContainerServiceId)?;
    let inferred_kind = raw
        .service_kind
        .is_none()
        .then(|| inferred_service_kind(&raw.image))
        .flatten();
    let image = ContainerImageReference::parse(raw.image)
        .map_err(PackageManifestError::InvalidContainerImage)?;
    let mut service = ContainerService::new(id, image);

    if let Some(kind) = raw.service_kind {
        let kind = RuntimeEntrypointId::parse(kind).map_err(|_| {
            PackageManifestError::InvalidContainerServiceField("service kind is invalid")
        })?;
        service = service.with_service_kind(kind);
    } else if let Some(kind) = inferred_kind {
        if let Ok(kind) = RuntimeEntrypointId::parse(kind) {
            service = service.with_service_kind(kind);
        }
    }
    if let Some(sharing) = raw.sharing {
        service = service.with_sharing(ContainerSharing::parse(&sharing).ok_or(
            PackageManifestError::InvalidContainerServiceField("sharing mode is invalid"),
        )?);
    }
    if let Some(sharing_env) = raw.sharing_env {
        let mut env = ContainerSharingEnv::new();
        let parse_name = |value: String| {
            ContainerEnvironmentName::parse(value).map_err(|_| {
                PackageManifestError::InvalidContainerServiceField(
                    "sharing environment name is invalid",
                )
            })
        };
        if let Some(name) = sharing_env.host {
            env = env.with_host(parse_name(name)?);
        }
        if let Some(name) = sharing_env.port {
            env = env.with_port(parse_name(name)?);
        }
        if let Some(name) = sharing_env.database {
            env = env.with_database(parse_name(name)?);
        }
        if let Some(name) = sharing_env.user {
            env = env.with_user(parse_name(name)?);
        }
        if let Some(name) = sharing_env.password {
            env = env.with_password(parse_name(name)?);
        }
        service = service.with_sharing_env(env);
    }
    let min_version = raw
        .min_version
        .map(|value| {
            AppVersion::parse(&value).map_err(|_| {
                PackageManifestError::InvalidContainerServiceField("min version is invalid")
            })
        })
        .transpose()?;
    let fixed_version = raw
        .fixed_version
        .map(|value| {
            AppVersion::parse(&value).map_err(|_| {
                PackageManifestError::InvalidContainerServiceField("fixed version is invalid")
            })
        })
        .transpose()?;
    if min_version.is_some() && fixed_version.is_some() {
        return Err(PackageManifestError::InvalidContainerServiceField(
            "min version and fixed version are mutually exclusive",
        ));
    }
    if (min_version.is_some() || fixed_version.is_some()) && service.service_kind().is_none() {
        return Err(PackageManifestError::InvalidContainerServiceField(
            "a service requirement needs a service kind",
        ));
    }
    if let Some(version) = min_version {
        service = service.with_min_version(version);
    }
    if let Some(version) = fixed_version {
        service = service.with_fixed_version(version);
    }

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
        other => Err(PackageManifestError::InvalidRuntimeKind(other.to_owned())),
    }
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
            Ok(if raw.kind == "web-asset" {
                RuntimeEntrypoint::web_asset(id, path)
            } else {
                RuntimeEntrypoint::container_artifact(id, path)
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
            let abi = raw.abi.ok_or(PackageManifestError::InvalidNativeArtifact(
                NativeArtifactError::EmptyAbi,
            ))?;
            let artifact = NativeArtifact::new(path, abi)
                .map_err(PackageManifestError::InvalidNativeArtifact)?;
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
            Self::InvalidServiceProvider => write!(
                f,
                "package manifest declares an invalid shared service provider"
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
            | Self::InvalidContainerServiceId
            | Self::InvalidContainerServiceField(_)
            | Self::InvalidServiceEndpoint
            | Self::InvalidServiceProvider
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

    #[test]
    fn parses_shared_service_provider_metadata() {
        let bytes = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"service.postgresql","version":"17.12.0","displayName":"PostgreSQL","runtime":{"kind":"container","services":[{"id":"postgres","image":"docker.io/library/postgres@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","serviceKind":"postgresql","sharing":"optional","sharingEnv":{"host":"DB_HOSTNAME","password":"DB_PASSWORD"}}],"entrypoints":[]},"service":{"kind":"postgresql","isolation":"database"},"lifecycle":"always-on"},"files":[]}"#;
        let manifest = PackageManifest::from_bytes(bytes.as_bytes()).unwrap();
        let provider = manifest.app().service().unwrap();
        assert_eq!(provider.kind().as_str(), "postgresql");
        assert_eq!(provider.isolation(), PackageServiceIsolation::Database);

        let service = &manifest.app().runtime().services()[0];
        assert_eq!(service.service_kind().unwrap().as_str(), "postgresql");
        assert_eq!(service.sharing(), ContainerSharing::Optional);
        assert_eq!(
            service.sharing_env().unwrap().host().unwrap().as_str(),
            "DB_HOSTNAME"
        );
        assert_eq!(
            service.sharing_env().unwrap().password().unwrap().as_str(),
            "DB_PASSWORD"
        );
        let app = manifest.to_app_manifest().unwrap();
        assert!(
            rumahl_core::AppManifestValidator::new()
                .validate(&app)
                .is_ok()
        );
    }

    #[test]
    fn parses_service_version_requirements() {
        let bytes = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"app.notes","version":"2.0.0","displayName":"Notes","runtime":{"kind":"container","services":[{"id":"database","image":"docker.io/library/postgres@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","serviceKind":"postgresql","minVersion":"17.0.0"},{"id":"cache","image":"docker.io/valkey/valkey@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","serviceKind":"valkey","fixedVersion":"9.2.2"}],"entrypoints":[]}},"files":[]}"#;
        let manifest = PackageManifest::from_bytes(bytes.as_bytes()).unwrap();
        let services = manifest.app().runtime().services();
        assert_eq!(
            services[0].min_version().map(ToString::to_string),
            Some("17.0.0".to_owned())
        );
        assert!(services[0].fixed_version().is_none());
        assert_eq!(
            services[1].fixed_version().map(ToString::to_string),
            Some("9.2.2".to_owned())
        );
        assert!(services[1].min_version().is_none());
    }

    #[test]
    fn rejects_conflicting_service_version_requirements() {
        let bytes = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"app.notes","version":"2.0.0","displayName":"Notes","runtime":{"kind":"container","services":[{"id":"database","image":"docker.io/library/postgres@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","serviceKind":"postgresql","minVersion":"17.0.0","fixedVersion":"19.0.0"}],"entrypoints":[]}},"files":[]}"#;
        assert!(PackageManifest::from_bytes(bytes.as_bytes()).is_err());
    }

    #[test]
    fn infers_a_standard_service_kind_for_existing_packages() {
        let bytes = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"app.mealie","version":"1.0.0","displayName":"Mealie","runtime":{"kind":"container","services":[{"id":"database","image":"docker.io/library/postgres@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}],"entrypoints":[]}},"files":[]}"#;
        let manifest = PackageManifest::from_bytes(bytes.as_bytes()).unwrap();
        assert_eq!(
            manifest.app().runtime().services()[0]
                .service_kind()
                .unwrap()
                .as_str(),
            "postgresql"
        );
    }

    #[test]
    fn rejects_a_service_provider_without_a_matching_service() {
        let bytes = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"service.postgresql","version":"17.12.0","displayName":"PostgreSQL","runtime":{"kind":"container","services":[{"id":"postgres","image":"docker.io/library/postgres@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","serviceKind":"valkey"}],"entrypoints":[]},"service":{"kind":"postgresql","isolation":"database"}},"files":[]}"#;
        assert!(PackageManifest::from_bytes(bytes.as_bytes()).is_err());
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
    fn scoped_network_permissions_are_validated_per_runtime() {
        use rumahl_core::{
            AppManifestValidationError, AppManifestValidator, NetworkEgress, RuntimeKind,
        };

        let web = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.notes","version":"1.0.0","displayName":"Notes","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"index.html"}]},"permissions":[{"id":"com.rumahl.os.network.internet","scope":"user-selected","required":true}]},"files":[]}"#;
        let app = PackageManifest::from_bytes(web.as_bytes())
            .unwrap()
            .to_app_manifest()
            .unwrap();
        assert_eq!(app.network_egress(), NetworkEgress::Internet);
        assert!(AppManifestValidator::new().validate(&app).is_ok());

        // Native apps share the host network; a scoped permission would be a
        // promise the platform cannot keep, so it is rejected.
        let native = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.native","version":"1.0.0","displayName":"Native","runtime":{"kind":"native","entrypoints":[{"id":"main","kind":"native-artifact","path":"runtime/app","abi":"x86_64-unknown-linux-gnu"}]},"permissions":[{"id":"com.rumahl.os.network.local","scope":"user-selected","required":true}]},"files":[]}"#;
        let app = PackageManifest::from_bytes(native.as_bytes())
            .unwrap()
            .to_app_manifest()
            .unwrap();
        assert_eq!(
            AppManifestValidator::new().validate(&app),
            Err(AppManifestValidationError::NetworkScopeUnsupportedForRuntime(RuntimeKind::Native))
        );

        // A host-network service bypasses the app bridge, so the scoped
        // permission cannot be enforced either.
        let container = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.box","version":"1.0.0","displayName":"Box","runtime":{"kind":"container","services":[{"id":"main","image":"docker.io/library/nginx@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","network":"host"},{"id":"web","image":"docker.io/library/nginx@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","network":"bridge"}],"entrypoints":[{"id":"main","kind":"endpoint","service":"web","endpoint":"web","protocol":"http","port":8080,"path":"/"}]},"permissions":[{"id":"com.rumahl.os.network.local","scope":"user-selected","required":true}]},"files":[]}"#;
        let app = PackageManifest::from_bytes(container.as_bytes())
            .unwrap()
            .to_app_manifest()
            .unwrap();
        assert_eq!(
            AppManifestValidator::new().validate(&app),
            Err(AppManifestValidationError::NetworkScopeRequiresBridgeRuntime)
        );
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

        for entrypoint in [
            r#"{"id":"main","kind":"native-artifact","path":"runtime/app"}"#,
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
    fn rejects_invalid_or_duplicate_surfaces() {
        let invalid = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.clock","version":"1.0.0","displayName":"Clock","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"index.html"}]},"surfaces":[{"id":"com.rumahl.clock.desktop","slot":"somewhere","kind":"companion","size":"medium","placement":"bottom-right","tone":"accent","icon":"pulse"}]},"files":[]}"#;
        assert!(PackageManifest::from_bytes(invalid.as_bytes()).is_err());

        let duplicate = r#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.clock","version":"1.0.0","displayName":"Clock","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"index.html"}]},"surfaces":[{"id":"com.rumahl.clock.desktop","slot":"both","kind":"companion","size":"medium","placement":"bottom-right","tone":"accent","icon":"pulse"},{"id":"com.rumahl.clock.desktop","slot":"both","kind":"badge","size":"small","placement":"top-left","tone":"mint","icon":"dot"}]},"files":[]}"#;
        assert!(PackageManifest::from_bytes(duplicate.as_bytes()).is_err());
    }
}
