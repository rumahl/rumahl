use std::error::Error;
use std::fmt;

use rumahl_core::{
    AppDatabaseDeclaration, AppDatabaseId, AppId, AppIdentity, AppManifest, AppSettingDeclaration,
    AppSettingKey, AppSettingKind, AppSettingOption, AppVersion, CapabilityId, CommandAction,
    CommandContributionDeclaration, ConnectorDeclaration, ConnectorTarget,
    ContainerEndpointProtocol, ContainerHttpEndpoint, ContributionDeclaration, ContributionId,
    EventName, GrantId, GrantValidity, Identity, InstallationId, InstalledAppSnapshot,
    NativeArtifact, OidcCallbackPath, OidcClientDeclaration, OidcClientType, OidcScope,
    PackagePath, PermissionGrantSnapshot, PermissionId, PermissionRequest, PermissionScope,
    PlatformSnapshot, PreferredStreamSize, PublisherId, ResourceKey, ResourceKind,
    ResourceNamespace, ResourceRef, RuntimeDescriptor, RuntimeEndpointId, RuntimeEntrypoint,
    RuntimeEntrypointId, RuntimeEntrypointTarget, RuntimeKind, RuntimeLifecycle, ServiceId,
    ServiceIdentity, StreamPresentation, SurfaceDeclaration, SurfaceIcon, SurfaceKind,
    SurfacePlacement, SurfaceSize, SurfaceSlot, SurfaceTone, UnixTimestamp, UserId, UserIdentity,
};
use serde::{Deserialize, Serialize};

#[derive(Debug)]
pub(crate) struct WireSnapshotError {
    message: String,
}

impl WireSnapshotError {
    fn invalid(field: &str, error: impl fmt::Display) -> Self {
        Self {
            message: format!("invalid {field}: {error}"),
        }
    }
}

impl fmt::Display for WireSnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for WireSnapshotError {}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireSnapshot {
    version: u32,
    installed_apps: Vec<WireInstalledApp>,
    grants: Vec<WireGrant>,
}

impl WireSnapshot {
    pub(crate) fn capture(snapshot: &PlatformSnapshot) -> Self {
        Self {
            version: snapshot.version(),
            installed_apps: snapshot
                .installed_apps()
                .iter()
                .map(WireInstalledApp::capture)
                .collect(),
            grants: snapshot.grants().iter().map(WireGrant::capture).collect(),
        }
    }

    pub(crate) fn version(&self) -> u32 {
        self.version
    }

    pub(crate) fn into_domain(self) -> Result<PlatformSnapshot, WireSnapshotError> {
        let installed_apps = self
            .installed_apps
            .into_iter()
            .map(WireInstalledApp::into_domain)
            .collect::<Result<Vec<_>, _>>()?;
        let grants = self
            .grants
            .into_iter()
            .map(WireGrant::into_domain)
            .collect::<Result<Vec<_>, _>>()?;

        Ok(PlatformSnapshot::new(self.version, installed_apps, grants))
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireInstalledApp {
    identity: WireAppIdentity,
    manifest: WireManifest,
}

impl WireInstalledApp {
    pub(crate) fn capture(snapshot: &InstalledAppSnapshot) -> Self {
        Self {
            identity: WireAppIdentity::capture(snapshot.identity()),
            manifest: WireManifest::capture(snapshot.manifest()),
        }
    }

    pub(crate) fn into_domain(self) -> Result<InstalledAppSnapshot, WireSnapshotError> {
        InstalledAppSnapshot::new(self.identity.into_domain()?, self.manifest.into_domain()?)
            .map_err(|error| WireSnapshotError::invalid("installed app", error))
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireAppIdentity {
    app_id: String,
    installation_id: String,
    publisher_id: String,
}

impl WireAppIdentity {
    fn capture(identity: &AppIdentity) -> Self {
        Self {
            app_id: identity.app_id().as_str().to_owned(),
            installation_id: identity.installation_id().to_string(),
            publisher_id: identity.publisher_id().as_str().to_owned(),
        }
    }

    fn into_domain(self) -> Result<AppIdentity, WireSnapshotError> {
        Ok(AppIdentity::new(
            AppId::parse(&self.app_id)
                .map_err(|error| WireSnapshotError::invalid("app identity app_id", error))?,
            InstallationId::parse(&self.installation_id).map_err(|error| {
                WireSnapshotError::invalid("app identity installation_id", error)
            })?,
            PublisherId::parse(&self.publisher_id)
                .map_err(|error| WireSnapshotError::invalid("app identity publisher_id", error))?,
        ))
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireManifest {
    app_id: String,
    publisher_id: String,
    version: String,
    display_name: String,
    runtime: WireRuntime,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lifecycle: Option<String>,
    permission_requests: Vec<WirePermissionRequest>,
    provided_capabilities: Vec<String>,
    contributions: Vec<WireContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    surfaces: Vec<WireSurface>,
    event_subscriptions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    databases: Vec<WireAppDatabase>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    settings: Vec<WireSetting>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    connectors: Vec<WireConnector>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    oidc_client: Option<WireOidcClient>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stream_presentation: Option<WireStreamPresentation>,
}

impl WireManifest {
    fn capture(manifest: &AppManifest) -> Self {
        Self {
            app_id: manifest.app_id().as_str().to_owned(),
            publisher_id: manifest.publisher_id().as_str().to_owned(),
            version: manifest.version().to_string(),
            display_name: manifest.display_name().to_owned(),
            runtime: WireRuntime::capture(manifest.runtime()),
            lifecycle: match manifest.lifecycle() {
                RuntimeLifecycle::OnDemand => None,
                other => Some(other.as_str().to_owned()),
            },
            permission_requests: manifest
                .permission_requests()
                .iter()
                .map(WirePermissionRequest::capture)
                .collect(),
            provided_capabilities: manifest
                .provided_capabilities()
                .iter()
                .map(|capability| capability.as_str().to_owned())
                .collect(),
            contributions: manifest
                .contributions()
                .iter()
                .map(WireContribution::capture)
                .collect(),
            surfaces: manifest
                .surfaces()
                .iter()
                .map(WireSurface::capture)
                .collect(),
            event_subscriptions: manifest
                .event_subscriptions()
                .iter()
                .map(|event| event.as_str().to_owned())
                .collect(),
            databases: manifest
                .databases()
                .iter()
                .map(WireAppDatabase::capture)
                .collect(),
            settings: manifest
                .settings()
                .iter()
                .map(WireSetting::capture)
                .collect(),
            connectors: manifest
                .connectors()
                .iter()
                .map(WireConnector::capture)
                .collect(),
            oidc_client: manifest.oidc_client().map(WireOidcClient::capture),
            stream_presentation: manifest
                .stream_presentation()
                .map(WireStreamPresentation::capture),
        }
    }

    fn into_domain(self) -> Result<AppManifest, WireSnapshotError> {
        let mut manifest = AppManifest::new(
            AppId::parse(&self.app_id)
                .map_err(|error| WireSnapshotError::invalid("manifest app_id", error))?,
            PublisherId::parse(&self.publisher_id)
                .map_err(|error| WireSnapshotError::invalid("manifest publisher_id", error))?,
            AppVersion::parse(&self.version)
                .map_err(|error| WireSnapshotError::invalid("manifest version", error))?,
            self.display_name,
            self.runtime.into_domain()?,
        )
        .map_err(|error| WireSnapshotError::invalid("manifest", error))?;

        if let Some(lifecycle) = self.lifecycle.as_deref() {
            let lifecycle = RuntimeLifecycle::parse(lifecycle).ok_or_else(|| {
                WireSnapshotError::invalid("manifest lifecycle", "unknown lifecycle")
            })?;
            manifest.set_lifecycle(lifecycle);
        }

        for request in self.permission_requests {
            manifest
                .add_permission_request(request.into_domain()?)
                .map_err(|error| {
                    WireSnapshotError::invalid("manifest permission request", error)
                })?;
        }

        for capability in self.provided_capabilities {
            manifest
                .add_provided_capability(CapabilityId::parse(&capability).map_err(|error| {
                    WireSnapshotError::invalid("manifest provided capability", error)
                })?)
                .map_err(|error| {
                    WireSnapshotError::invalid("manifest provided capability", error)
                })?;
        }

        for contribution in self.contributions {
            manifest
                .add_contribution(contribution.into_domain()?)
                .map_err(|error| WireSnapshotError::invalid("manifest contribution", error))?;
        }

        for surface in self.surfaces {
            manifest
                .add_surface(surface.into_domain()?)
                .map_err(|error| WireSnapshotError::invalid("manifest surface", error))?;
        }

        for event in self.event_subscriptions {
            manifest
                .add_event_subscription(EventName::parse(&event).map_err(|error| {
                    WireSnapshotError::invalid("manifest event subscription", error)
                })?)
                .map_err(|error| {
                    WireSnapshotError::invalid("manifest event subscription", error)
                })?;
        }

        for database in self.databases {
            manifest
                .add_database(database.into_domain()?)
                .map_err(|error| WireSnapshotError::invalid("manifest database", error))?;
        }

        for setting in self.settings {
            manifest
                .add_setting(setting.into_domain()?)
                .map_err(|error| WireSnapshotError::invalid("manifest setting", error))?;
        }

        for connector in self.connectors {
            manifest
                .add_connector(connector.into_domain()?)
                .map_err(|error| WireSnapshotError::invalid("manifest connector", error))?;
        }

        if let Some(oidc_client) = self.oidc_client {
            manifest
                .declare_oidc_client(oidc_client.into_domain()?)
                .map_err(|error| WireSnapshotError::invalid("manifest OIDC client", error))?;
        }

        if let Some(stream_presentation) = self.stream_presentation {
            manifest
                .declare_stream_presentation(stream_presentation.into_domain()?)
                .map_err(|error| {
                    WireSnapshotError::invalid("manifest stream presentation", error)
                })?;
        }

        Ok(manifest)
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireSetting {
    key: String,
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    kind: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    options: Vec<WireSettingOption>,
    #[serde(default)]
    required: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireSettingOption {
    value: String,
    label: String,
}

impl WireSetting {
    fn capture(setting: &AppSettingDeclaration) -> Self {
        let (kind, options) = match setting.kind() {
            AppSettingKind::Text => ("text".to_owned(), Vec::new()),
            AppSettingKind::Number => ("number".to_owned(), Vec::new()),
            AppSettingKind::Boolean => ("boolean".to_owned(), Vec::new()),
            AppSettingKind::Secret => ("secret".to_owned(), Vec::new()),
            AppSettingKind::Select { options } => (
                "select".to_owned(),
                options
                    .iter()
                    .map(|option| WireSettingOption {
                        value: option.value().to_owned(),
                        label: option.label().to_owned(),
                    })
                    .collect(),
            ),
        };
        Self {
            key: setting.key().as_str().to_owned(),
            title: setting.title().to_owned(),
            description: setting.description().map(str::to_owned),
            kind,
            options,
            required: setting.is_required(),
        }
    }

    fn into_domain(self) -> Result<AppSettingDeclaration, WireSnapshotError> {
        let key = AppSettingKey::parse(&self.key)
            .map_err(|error| WireSnapshotError::invalid("setting key", error))?;
        let kind = match self.kind.as_str() {
            "text" | "number" | "boolean" | "secret" => {
                if !self.options.is_empty() {
                    return Err(WireSnapshotError::invalid(
                        "setting options",
                        "options on a non-select setting",
                    ));
                }
                match self.kind.as_str() {
                    "text" => AppSettingKind::Text,
                    "number" => AppSettingKind::Number,
                    "secret" => AppSettingKind::Secret,
                    _ => AppSettingKind::Boolean,
                }
            }
            "select" => {
                if self.options.is_empty() {
                    return Err(WireSnapshotError::invalid(
                        "setting options",
                        "select setting without options",
                    ));
                }
                let mut options = Vec::with_capacity(self.options.len());
                for option in self.options {
                    options
                        .push(AppSettingOption::new(option.value, option.label).map_err(
                            |error| WireSnapshotError::invalid("setting option", error),
                        )?);
                }
                AppSettingKind::Select { options }
            }
            other => {
                return Err(WireSnapshotError::invalid(
                    "setting kind",
                    format!("unknown kind {other:?}"),
                ));
            }
        };
        let mut declaration = AppSettingDeclaration::new(key, self.title, kind)
            .map_err(|error| WireSnapshotError::invalid("setting", error))?;
        if let Some(description) = self.description {
            declaration = declaration
                .with_description(description)
                .map_err(|error| WireSnapshotError::invalid("setting description", error))?;
        }
        if self.required {
            declaration = declaration.required();
        }
        Ok(declaration)
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireStreamPresentation {
    app_entrypoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preferred_size: Option<WirePreferredStreamSize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preferred_frame_rate: Option<u8>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WirePreferredStreamSize {
    width: u16,
    height: u16,
}

impl WireStreamPresentation {
    fn capture(presentation: &StreamPresentation) -> Self {
        Self {
            app_entrypoint: presentation.app_entrypoint().as_str().to_owned(),
            preferred_size: presentation
                .preferred_size()
                .map(|size| WirePreferredStreamSize {
                    width: size.width(),
                    height: size.height(),
                }),
            preferred_frame_rate: presentation.preferred_frame_rate(),
        }
    }

    fn into_domain(self) -> Result<StreamPresentation, WireSnapshotError> {
        let size = self
            .preferred_size
            .map(|size| {
                PreferredStreamSize::new(size.width, size.height)
                    .map_err(|error| WireSnapshotError::invalid("preferred stream size", error))
            })
            .transpose()?;
        StreamPresentation::new(
            RuntimeEntrypointId::parse(self.app_entrypoint)
                .map_err(|error| WireSnapshotError::invalid("stream app entrypoint", error))?,
            size,
            self.preferred_frame_rate,
        )
        .map_err(|error| WireSnapshotError::invalid("stream presentation", error))
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireConnector {
    target: String,
    entrypoint: String,
}

impl WireConnector {
    fn capture(connector: &ConnectorDeclaration) -> Self {
        Self {
            target: connector.target().as_str().to_owned(),
            entrypoint: connector.entrypoint().as_str().to_owned(),
        }
    }

    fn into_domain(self) -> Result<ConnectorDeclaration, WireSnapshotError> {
        let target = ConnectorTarget::parse(self.target)
            .map_err(|error| WireSnapshotError::invalid("connector target", error))?;
        let entrypoint = RuntimeEntrypointId::parse(self.entrypoint)
            .map_err(|error| WireSnapshotError::invalid("connector entrypoint", error))?;
        Ok(ConnectorDeclaration::new(target, entrypoint))
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireAppDatabase {
    id: String,
}

impl WireAppDatabase {
    fn capture(declaration: &AppDatabaseDeclaration) -> Self {
        Self {
            id: declaration.id().as_str().to_owned(),
        }
    }

    fn into_domain(self) -> Result<AppDatabaseDeclaration, WireSnapshotError> {
        AppDatabaseId::parse(self.id)
            .map(AppDatabaseDeclaration::new)
            .map_err(|error| WireSnapshotError::invalid("app database id", error))
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireOidcClient {
    client_type: WireOidcClientType,
    callback_entrypoint: String,
    callback_path: String,
    scopes: Vec<WireOidcScope>,
}

impl WireOidcClient {
    fn capture(declaration: &OidcClientDeclaration) -> Self {
        Self {
            client_type: declaration.client_type().into(),
            callback_entrypoint: declaration.callback_entrypoint().as_str().to_owned(),
            callback_path: declaration.callback_path().as_str().to_owned(),
            scopes: declaration
                .scopes()
                .iter()
                .copied()
                .map(Into::into)
                .collect(),
        }
    }

    fn into_domain(self) -> Result<OidcClientDeclaration, WireSnapshotError> {
        OidcClientDeclaration::new(
            self.client_type.into(),
            RuntimeEntrypointId::parse(self.callback_entrypoint)
                .map_err(|error| WireSnapshotError::invalid("OIDC callback entrypoint", error))?,
            OidcCallbackPath::parse(self.callback_path)
                .map_err(|error| WireSnapshotError::invalid("OIDC callback path", error))?,
            self.scopes.into_iter().map(Into::into).collect(),
        )
        .map_err(|error| WireSnapshotError::invalid("OIDC client declaration", error))
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WireOidcClientType {
    Public,
    Confidential,
}

impl From<OidcClientType> for WireOidcClientType {
    fn from(value: OidcClientType) -> Self {
        match value {
            OidcClientType::Public => Self::Public,
            OidcClientType::Confidential => Self::Confidential,
        }
    }
}

impl From<WireOidcClientType> for OidcClientType {
    fn from(value: WireOidcClientType) -> Self {
        match value {
            WireOidcClientType::Public => Self::Public,
            WireOidcClientType::Confidential => Self::Confidential,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WireOidcScope {
    OpenId,
    Profile,
    Email,
    OfflineAccess,
}

impl From<OidcScope> for WireOidcScope {
    fn from(value: OidcScope) -> Self {
        match value {
            OidcScope::OpenId => Self::OpenId,
            OidcScope::Profile => Self::Profile,
            OidcScope::Email => Self::Email,
            OidcScope::OfflineAccess => Self::OfflineAccess,
        }
    }
}

impl From<WireOidcScope> for OidcScope {
    fn from(value: WireOidcScope) -> Self {
        match value {
            WireOidcScope::OpenId => Self::OpenId,
            WireOidcScope::Profile => Self::Profile,
            WireOidcScope::Email => Self::Email,
            WireOidcScope::OfflineAccess => Self::OfflineAccess,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRuntime {
    kind: WireRuntimeKind,
    entrypoints: Vec<WireRuntimeEntrypoint>,
}

impl WireRuntime {
    fn capture(runtime: &RuntimeDescriptor) -> Self {
        Self {
            kind: runtime.kind().into(),
            entrypoints: runtime
                .entrypoints()
                .iter()
                .map(WireRuntimeEntrypoint::capture)
                .collect(),
        }
    }

    fn into_domain(self) -> Result<RuntimeDescriptor, WireSnapshotError> {
        let mut runtime = RuntimeDescriptor::new(self.kind.into());

        for entrypoint in self.entrypoints {
            runtime
                .add_entrypoint(entrypoint.into_domain()?)
                .map_err(|error| WireSnapshotError::invalid("runtime entrypoint", error))?;
        }

        Ok(runtime)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WireRuntimeKind {
    Web,
    Container,
    Native,
}

impl From<RuntimeKind> for WireRuntimeKind {
    fn from(kind: RuntimeKind) -> Self {
        match kind {
            RuntimeKind::Web => Self::Web,
            RuntimeKind::Container => Self::Container,
            RuntimeKind::Native => Self::Native,
        }
    }
}

impl From<WireRuntimeKind> for RuntimeKind {
    fn from(kind: WireRuntimeKind) -> Self {
        match kind {
            WireRuntimeKind::Web => Self::Web,
            WireRuntimeKind::Container => Self::Container,
            WireRuntimeKind::Native => Self::Native,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
enum WireRuntimeEntrypoint {
    WebAsset {
        id: String,
        path: String,
    },
    ContainerArtifact {
        id: String,
        path: String,
    },
    Endpoint {
        id: String,
        endpoint: String,
        /// Absent in snapshots written before container HTTP endpoints.
        #[serde(default)]
        http: Option<WireContainerHttpEndpoint>,
    },
    NativeArtifact {
        id: String,
        path: String,
        abi: String,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireContainerHttpEndpoint {
    protocol: String,
    port: u16,
    path: String,
    #[serde(default)]
    health: Option<String>,
}

impl WireRuntimeEntrypoint {
    fn capture(entrypoint: &RuntimeEntrypoint) -> Self {
        let id = entrypoint.id().as_str().to_owned();

        match entrypoint.target() {
            RuntimeEntrypointTarget::WebAsset(path) => Self::WebAsset {
                id,
                path: path.as_str().to_owned(),
            },
            RuntimeEntrypointTarget::ContainerArtifact(path) => Self::ContainerArtifact {
                id,
                path: path.as_str().to_owned(),
            },
            RuntimeEntrypointTarget::Endpoint(endpoint) => Self::Endpoint {
                id,
                endpoint: endpoint.id().as_str().to_owned(),
                http: endpoint.http().map(|http| WireContainerHttpEndpoint {
                    protocol: http.protocol().as_str().to_owned(),
                    port: http.port(),
                    path: http.path().to_owned(),
                    health: http.health_path().map(str::to_owned),
                }),
            },
            RuntimeEntrypointTarget::NativeArtifact(artifact) => Self::NativeArtifact {
                id,
                path: artifact.path().as_str().to_owned(),
                abi: artifact.abi().to_owned(),
            },
        }
    }

    fn into_domain(self) -> Result<RuntimeEntrypoint, WireSnapshotError> {
        match self {
            Self::WebAsset { id, path } => Ok(RuntimeEntrypoint::web_asset(
                parse_entrypoint_id(&id)?,
                PackagePath::parse(&path)
                    .map_err(|error| WireSnapshotError::invalid("web asset path", error))?,
            )),
            Self::ContainerArtifact { id, path } => Ok(RuntimeEntrypoint::container_artifact(
                parse_entrypoint_id(&id)?,
                PackagePath::parse(&path).map_err(|error| {
                    WireSnapshotError::invalid("container artifact path", error)
                })?,
            )),
            Self::Endpoint { id, endpoint, http } => {
                let id = parse_entrypoint_id(&id)?;
                let endpoint = RuntimeEndpointId::parse(&endpoint)
                    .map_err(|error| WireSnapshotError::invalid("runtime endpoint", error))?;
                let Some(http) = http else {
                    return Ok(RuntimeEntrypoint::endpoint(id, endpoint));
                };
                let protocol =
                    ContainerEndpointProtocol::parse(&http.protocol).map_err(|error| {
                        WireSnapshotError::invalid("container endpoint protocol", error)
                    })?;
                let http = ContainerHttpEndpoint::new(
                    protocol,
                    http.port,
                    &http.path,
                    http.health.as_deref(),
                )
                .map_err(|error| WireSnapshotError::invalid("container endpoint", error))?;
                Ok(RuntimeEntrypoint::container_endpoint(id, endpoint, http))
            }
            Self::NativeArtifact { id, path, abi } => Ok(RuntimeEntrypoint::native_artifact(
                parse_entrypoint_id(&id)?,
                NativeArtifact::new(
                    PackagePath::parse(&path).map_err(|error| {
                        WireSnapshotError::invalid("native artifact path", error)
                    })?,
                    abi,
                )
                .map_err(|error| WireSnapshotError::invalid("native artifact", error))?,
            )),
        }
    }
}

fn parse_entrypoint_id(value: &str) -> Result<RuntimeEntrypointId, WireSnapshotError> {
    RuntimeEntrypointId::parse(value)
        .map_err(|error| WireSnapshotError::invalid("runtime entrypoint id", error))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WirePermissionRequest {
    permission: String,
    scope: WirePermissionScope,
    required: bool,
    reason: Option<String>,
}

impl WirePermissionRequest {
    fn capture(request: &PermissionRequest) -> Self {
        Self {
            permission: request.permission().as_str().to_owned(),
            scope: request.requested_scope().into(),
            required: request.required(),
            reason: request.reason().map(str::to_owned),
        }
    }

    fn into_domain(self) -> Result<PermissionRequest, WireSnapshotError> {
        Ok(PermissionRequest::new(
            PermissionId::parse(&self.permission)
                .map_err(|error| WireSnapshotError::invalid("permission request id", error))?,
            self.scope.into(),
            self.required,
            self.reason,
        ))
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
enum WireContribution {
    Command {
        id: String,
        title: String,
        action: WireCommandAction,
    },
    Search {
        id: String,
        capability: String,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireSurface {
    id: String,
    slot: String,
    kind: String,
    size: String,
    placement: String,
    tone: String,
    icon: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entrypoint: Option<String>,
}

impl WireSurface {
    fn capture(surface: &SurfaceDeclaration) -> Self {
        Self {
            id: surface.id().as_str().to_owned(),
            slot: surface.slot().as_str().to_owned(),
            kind: surface.kind().as_str().to_owned(),
            size: surface.size().as_str().to_owned(),
            placement: surface.placement().as_str().to_owned(),
            tone: surface.tone().as_str().to_owned(),
            icon: surface.icon().as_str().to_owned(),
            entrypoint: surface
                .entrypoint()
                .map(|entrypoint| entrypoint.as_str().to_owned()),
        }
    }

    fn into_domain(self) -> Result<SurfaceDeclaration, WireSnapshotError> {
        Ok(SurfaceDeclaration::new(
            ContributionId::parse(&self.id)
                .map_err(|error| WireSnapshotError::invalid("surface id", error))?,
            SurfaceSlot::parse(&self.slot)
                .ok_or_else(|| WireSnapshotError::invalid("surface slot", &self.slot))?,
            SurfaceKind::parse(&self.kind)
                .ok_or_else(|| WireSnapshotError::invalid("surface kind", &self.kind))?,
            SurfaceSize::parse(&self.size)
                .ok_or_else(|| WireSnapshotError::invalid("surface size", &self.size))?,
            SurfacePlacement::parse(&self.placement)
                .ok_or_else(|| WireSnapshotError::invalid("surface placement", &self.placement))?,
            SurfaceTone::parse(&self.tone)
                .ok_or_else(|| WireSnapshotError::invalid("surface tone", &self.tone))?,
            SurfaceIcon::parse(&self.icon)
                .ok_or_else(|| WireSnapshotError::invalid("surface icon", &self.icon))?,
        )
        .with_entrypoint(
            self.entrypoint
                .map(|entrypoint| {
                    RuntimeEntrypointId::parse(entrypoint)
                        .map_err(|error| WireSnapshotError::invalid("surface entrypoint", error))
                })
                .transpose()?,
        ))
    }
}

impl WireContribution {
    fn capture(contribution: &ContributionDeclaration) -> Self {
        match contribution {
            ContributionDeclaration::Command(command) => Self::Command {
                id: command.id().as_str().to_owned(),
                title: command.title().to_owned(),
                action: WireCommandAction::capture(command.action()),
            },
            ContributionDeclaration::Search(search) => Self::Search {
                id: search.id().as_str().to_owned(),
                capability: search.capability().as_str().to_owned(),
            },
        }
    }

    fn into_domain(self) -> Result<ContributionDeclaration, WireSnapshotError> {
        match self {
            Self::Command { id, title, action } => Ok(CommandContributionDeclaration::new(
                ContributionId::parse(&id).map_err(|error| {
                    WireSnapshotError::invalid("command contribution id", error)
                })?,
                title,
                action.into_domain()?,
            )
            .map_err(|error| WireSnapshotError::invalid("command contribution", error))?
            .into()),
            Self::Search { id, capability } => Ok(rumahl_core::SearchContributionDeclaration::new(
                ContributionId::parse(&id)
                    .map_err(|error| WireSnapshotError::invalid("search contribution id", error))?,
                CapabilityId::parse(&capability).map_err(|error| {
                    WireSnapshotError::invalid("search contribution capability", error)
                })?,
            )
            .into()),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
enum WireCommandAction {
    InvokeCapability { capability: String },
    OpenApp { app_id: String },
}

impl WireCommandAction {
    fn capture(action: &CommandAction) -> Self {
        match action {
            CommandAction::InvokeCapability(capability) => Self::InvokeCapability {
                capability: capability.as_str().to_owned(),
            },
            CommandAction::OpenApp(app_id) => Self::OpenApp {
                app_id: app_id.as_str().to_owned(),
            },
        }
    }

    fn into_domain(self) -> Result<CommandAction, WireSnapshotError> {
        match self {
            Self::InvokeCapability { capability } => Ok(CommandAction::invoke_capability(
                CapabilityId::parse(&capability).map_err(|error| {
                    WireSnapshotError::invalid("command action capability", error)
                })?,
            )),
            Self::OpenApp { app_id } => Ok(CommandAction::open_app(
                AppId::parse(&app_id)
                    .map_err(|error| WireSnapshotError::invalid("command action app_id", error))?,
            )),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireGrant {
    id: String,
    subject: WireIdentity,
    permission: String,
    scope: WirePermissionScope,
    resources: Vec<WireResource>,
    granted_by: WireIdentity,
    /// Unix seconds after which the durable grant stops working. Absent on
    /// older payloads and on grants without an expiry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expires_at: Option<u64>,
}

impl WireGrant {
    fn capture(snapshot: &PermissionGrantSnapshot) -> Self {
        Self {
            id: snapshot.id().to_string(),
            subject: WireIdentity::capture(snapshot.subject()),
            permission: snapshot.permission().as_str().to_owned(),
            scope: snapshot.scope().into(),
            resources: snapshot
                .resources()
                .iter()
                .map(WireResource::capture)
                .collect(),
            granted_by: WireIdentity::capture(snapshot.granted_by()),
            expires_at: snapshot
                .validity()
                .expires_at()
                .map(|expires_at| expires_at.as_seconds()),
        }
    }

    fn into_domain(self) -> Result<PermissionGrantSnapshot, WireSnapshotError> {
        let validity = match self.expires_at {
            Some(seconds) => GrantValidity::durable_until(UnixTimestamp::from_seconds(seconds)),
            None => GrantValidity::durable(),
        };
        PermissionGrantSnapshot::new_with_validity(
            GrantId::parse(&self.id)
                .map_err(|error| WireSnapshotError::invalid("grant id", error))?,
            self.subject.into_domain()?,
            PermissionId::parse(&self.permission)
                .map_err(|error| WireSnapshotError::invalid("grant permission", error))?,
            self.scope.into(),
            self.resources
                .into_iter()
                .map(WireResource::into_domain)
                .collect::<Result<Vec<_>, _>>()?,
            self.granted_by.into_domain()?,
            validity,
        )
        .map_err(|error| WireSnapshotError::invalid("grant", error))
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
enum WireIdentity {
    User {
        id: String,
    },
    App {
        app_id: String,
        installation_id: String,
        publisher_id: String,
    },
    Service {
        id: String,
    },
}

impl WireIdentity {
    fn capture(identity: &Identity) -> Self {
        match identity {
            Identity::User(user) => Self::User {
                id: user.id().to_string(),
            },
            Identity::App(app) => Self::App {
                app_id: app.app_id().as_str().to_owned(),
                installation_id: app.installation_id().to_string(),
                publisher_id: app.publisher_id().as_str().to_owned(),
            },
            Identity::Service(service) => Self::Service {
                id: service.id().as_str().to_owned(),
            },
        }
    }

    fn into_domain(self) -> Result<Identity, WireSnapshotError> {
        match self {
            Self::User { id } => Ok(UserIdentity::new(
                UserId::parse(&id)
                    .map_err(|error| WireSnapshotError::invalid("user identity", error))?,
            )
            .into()),
            Self::App {
                app_id,
                installation_id,
                publisher_id,
            } => Ok(AppIdentity::new(
                AppId::parse(&app_id)
                    .map_err(|error| WireSnapshotError::invalid("app identity app_id", error))?,
                InstallationId::parse(&installation_id).map_err(|error| {
                    WireSnapshotError::invalid("app identity installation_id", error)
                })?,
                PublisherId::parse(&publisher_id).map_err(|error| {
                    WireSnapshotError::invalid("app identity publisher_id", error)
                })?,
            )
            .into()),
            Self::Service { id } => Ok(ServiceIdentity::new(
                ServiceId::parse(&id)
                    .map_err(|error| WireSnapshotError::invalid("service identity", error))?,
            )
            .into()),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WirePermissionScope {
    AppPrivate,
    UserOwn,
    UserSelected,
    Explicit,
    FamilyShared,
    System,
}

impl From<PermissionScope> for WirePermissionScope {
    fn from(scope: PermissionScope) -> Self {
        match scope {
            PermissionScope::AppPrivate => Self::AppPrivate,
            PermissionScope::UserOwn => Self::UserOwn,
            PermissionScope::UserSelected => Self::UserSelected,
            PermissionScope::Explicit => Self::Explicit,
            PermissionScope::FamilyShared => Self::FamilyShared,
            PermissionScope::System => Self::System,
        }
    }
}

impl From<WirePermissionScope> for PermissionScope {
    fn from(scope: WirePermissionScope) -> Self {
        match scope {
            WirePermissionScope::AppPrivate => Self::AppPrivate,
            WirePermissionScope::UserOwn => Self::UserOwn,
            WirePermissionScope::UserSelected => Self::UserSelected,
            WirePermissionScope::Explicit => Self::Explicit,
            WirePermissionScope::FamilyShared => Self::FamilyShared,
            WirePermissionScope::System => Self::System,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireResource {
    namespace: String,
    kind: String,
    key: String,
}

impl WireResource {
    fn capture(resource: &ResourceRef) -> Self {
        Self {
            namespace: resource.namespace().as_str().to_owned(),
            kind: resource.kind().as_str().to_owned(),
            key: resource.key().as_str().to_owned(),
        }
    }

    fn into_domain(self) -> Result<ResourceRef, WireSnapshotError> {
        Ok(ResourceRef::new(
            ResourceNamespace::parse(&self.namespace)
                .map_err(|error| WireSnapshotError::invalid("resource namespace", error))?,
            ResourceKind::parse(&self.kind)
                .map_err(|error| WireSnapshotError::invalid("resource kind", error))?,
            ResourceKey::parse(&self.key)
                .map_err(|error| WireSnapshotError::invalid("resource key", error))?,
        ))
    }
}

#[cfg(test)]
mod stream_presentation_tests {
    use super::*;

    fn container_manifest() -> AppManifest {
        let mut runtime = RuntimeDescriptor::container();
        runtime
            .add_entrypoint(RuntimeEntrypoint::container_artifact(
                RuntimeEntrypointId::parse("browser").unwrap(),
                PackagePath::parse("runtime/browser.oci").unwrap(),
            ))
            .unwrap();
        AppManifest::new(
            AppId::parse("com.rumahl.browser").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Browser",
            runtime,
        )
        .unwrap()
    }

    #[test]
    fn stream_presentation_survives_manifest_wire_roundtrip() {
        let mut manifest = container_manifest();
        manifest
            .declare_stream_presentation(
                StreamPresentation::new(
                    RuntimeEntrypointId::parse("browser").unwrap(),
                    Some(PreferredStreamSize::new(1920, 1080).unwrap()),
                    Some(60),
                )
                .unwrap(),
            )
            .unwrap();
        let json = serde_json::to_vec(&WireManifest::capture(&manifest)).unwrap();
        let restored: WireManifest = serde_json::from_slice(&json).unwrap();
        assert_eq!(restored.into_domain().unwrap(), manifest);
    }

    #[test]
    fn native_artifact_survives_manifest_wire_roundtrip() {
        let mut runtime = RuntimeDescriptor::native();
        runtime
            .add_entrypoint(RuntimeEntrypoint::native_artifact(
                RuntimeEntrypointId::parse("main").unwrap(),
                NativeArtifact::new(
                    PackagePath::parse("runtime/app").unwrap(),
                    "x86_64-unknown-linux-gnu",
                )
                .unwrap(),
            ))
            .unwrap();
        let manifest = AppManifest::new(
            AppId::parse("com.rumahl.native").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Native",
            runtime,
        )
        .unwrap();
        let json = serde_json::to_vec(&WireManifest::capture(&manifest)).unwrap();
        let restored: WireManifest = serde_json::from_slice(&json).unwrap();
        assert_eq!(restored.into_domain().unwrap(), manifest);
    }

    #[test]
    fn container_http_endpoint_survives_manifest_wire_roundtrip() {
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
                ContainerHttpEndpoint::http(8096, "/", Some("/health")).unwrap(),
            ))
            .unwrap();
        let manifest = AppManifest::new(
            AppId::parse("org.jellyfin.server").unwrap(),
            PublisherId::parse("org.jellyfin").unwrap(),
            AppVersion::new(1, 0, 0),
            "Jellyfin",
            runtime,
        )
        .unwrap();

        let json = serde_json::to_vec(&WireManifest::capture(&manifest)).unwrap();
        let restored: WireManifest = serde_json::from_slice(&json).unwrap();
        assert_eq!(restored.into_domain().unwrap(), manifest);
    }

    #[test]
    fn old_manifest_without_stream_field_stays_valid() {
        let manifest = container_manifest();
        let json = serde_json::to_vec(&WireManifest::capture(&manifest)).unwrap();
        assert!(!String::from_utf8_lossy(&json).contains("stream_presentation"));
        let restored: WireManifest = serde_json::from_slice(&json).unwrap();
        assert_eq!(restored.into_domain().unwrap(), manifest);
    }

    #[test]
    fn malformed_stream_preferences_fail_closed() {
        let manifest = container_manifest();
        let mut json = serde_json::to_value(WireManifest::capture(&manifest)).unwrap();
        json["stream_presentation"] = serde_json::json!({
            "app_entrypoint": "browser",
            "preferred_frame_rate": 0,
        });
        let wire: WireManifest = serde_json::from_value(json).unwrap();
        assert!(wire.into_domain().is_err());
    }

    #[test]
    fn app_cannot_declare_stream_transport_or_codec() {
        let manifest = container_manifest();
        let mut json = serde_json::to_value(WireManifest::capture(&manifest)).unwrap();
        json["stream_presentation"] = serde_json::json!({
            "app_entrypoint": "browser",
            "transport": "webrtc",
            "codec": "h264",
        });
        assert!(serde_json::from_value::<WireManifest>(json).is_err());
    }
}

#[cfg(test)]
mod surface_tests {
    use super::*;
    use rumahl_core::{
        SurfaceDeclaration, SurfaceIcon, SurfaceKind, SurfacePlacement, SurfaceSize, SurfaceSlot,
        SurfaceTone,
    };

    fn manifest() -> AppManifest {
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.clock").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Clock",
            RuntimeDescriptor::web(),
        )
        .unwrap();
        manifest
            .add_surface(SurfaceDeclaration::new(
                ContributionId::parse("com.rumahl.clock.desktop").unwrap(),
                SurfaceSlot::Both,
                SurfaceKind::Companion,
                SurfaceSize::Medium,
                SurfacePlacement::BottomRight,
                SurfaceTone::Accent,
                SurfaceIcon::Pulse,
            ))
            .unwrap();
        manifest
    }

    #[test]
    fn surfaces_survive_manifest_wire_roundtrip() {
        let manifest = manifest();
        let json = serde_json::to_vec(&WireManifest::capture(&manifest)).unwrap();
        let restored: WireManifest = serde_json::from_slice(&json).unwrap();
        let restored = restored.into_domain().unwrap();
        assert_eq!(restored, manifest);
        assert_eq!(restored.surfaces().len(), 1);
        assert_eq!(restored.surfaces()[0].kind(), SurfaceKind::Companion);
    }

    #[test]
    fn surface_entrypoint_survives_manifest_wire_roundtrip() {
        let mut manifest = manifest();
        let mut surface = manifest.surfaces()[0]
            .clone()
            .with_entrypoint(Some(RuntimeEntrypointId::parse("overlay").unwrap()));
        let mut updated = AppManifest::new(
            AppId::parse("com.rumahl.clock").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Clock",
            RuntimeDescriptor::web(),
        )
        .unwrap();
        surface = surface.clone();
        updated.add_surface(surface).unwrap();
        manifest = updated;
        let json = serde_json::to_value(WireManifest::capture(&manifest)).unwrap();
        assert_eq!(json["surfaces"][0]["entrypoint"], "overlay");
        let restored = serde_json::from_value::<WireManifest>(json)
            .unwrap()
            .into_domain()
            .unwrap();
        assert_eq!(
            restored.surfaces()[0]
                .entrypoint()
                .map(|value| value.as_str()),
            Some("overlay")
        );
    }

    #[test]
    fn invalid_surface_data_fails_closed() {
        let manifest = manifest();
        let mut json = serde_json::to_value(WireManifest::capture(&manifest)).unwrap();
        json["surfaces"][0]["placement"] = serde_json::json!("middle");
        let wire: WireManifest = serde_json::from_value(json).unwrap();
        assert!(wire.into_domain().is_err());
    }
}
