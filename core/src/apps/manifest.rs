use std::error::Error;
use std::fmt;

use crate::{
    AppDatabaseDeclaration, AppId, CapabilityId, EventName, PermissionRequest, PermissionScope,
    PublisherId, RuntimeDescriptor, RuntimeDescriptorError, RuntimeEntrypointId,
};

use super::settings::{self, AppSettingDeclaration};
use super::{
    AppVersion, ConnectorDeclaration, ContributionDeclaration, NetworkEgress,
    OidcClientDeclaration, StreamPresentation, SurfaceDeclaration,
};

/// When an app's runtime runs. Orthogonal to `RuntimeKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RuntimeLifecycle {
    /// Starts on demand (when a window opens) and stops when idle. Default.
    #[default]
    OnDemand,
    /// Runs continuously in the background once installed (a service).
    AlwaysOn,
}

impl RuntimeLifecycle {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OnDemand => "on-demand",
            Self::AlwaysOn => "always-on",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "on-demand" => Some(Self::OnDemand),
            "always-on" => Some(Self::AlwaysOn),
            _ => None,
        }
    }
}

/// How a shared service provider separates app data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceIsolation {
    /// Each app gets its own database and credentials.
    Database,
    /// Each app gets its own keyspace in the same cache.
    Keyspace,
}

impl ServiceIsolation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Database => "database",
            Self::Keyspace => "keyspace",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "database" => Some(Self::Database),
            "keyspace" => Some(Self::Keyspace),
            _ => None,
        }
    }
}

/// The signed identity of a standalone shared service app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceProvider {
    kind: RuntimeEntrypointId,
    isolation: ServiceIsolation,
}

impl ServiceProvider {
    pub fn new(kind: RuntimeEntrypointId, isolation: ServiceIsolation) -> Self {
        Self { kind, isolation }
    }

    pub fn kind(&self) -> &RuntimeEntrypointId {
        &self.kind
    }

    pub fn isolation(&self) -> ServiceIsolation {
        self.isolation
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppManifest {
    app_id: AppId,
    publisher_id: PublisherId,
    version: AppVersion,
    display_name: String,
    runtime: RuntimeDescriptor,
    service_provider: Option<ServiceProvider>,
    lifecycle: RuntimeLifecycle,
    permission_requests: Vec<PermissionRequest>,
    provided_capabilities: Vec<CapabilityId>,
    contributions: Vec<ContributionDeclaration>,
    surfaces: Vec<SurfaceDeclaration>,
    event_subscriptions: Vec<EventName>,
    databases: Vec<AppDatabaseDeclaration>,
    settings: Vec<AppSettingDeclaration>,
    connectors: Vec<ConnectorDeclaration>,
    oidc_client: Option<OidcClientDeclaration>,
    stream_presentation: Option<StreamPresentation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppManifestError {
    EmptyDisplayName,
    DisplayNameTooLong,
    DuplicatePermissionRequest,
    DuplicateProvidedCapability,
    DuplicateContribution,
    DuplicateSurface,
    TooManySurfaces,
    DuplicateEventSubscription,
    DuplicateDatabaseDeclaration,
    TooManyDatabaseDeclarations,
    DuplicateSetting,
    TooManySettings,
    DuplicateConnector,
    DuplicateOidcClientDeclaration,
    DuplicateStreamPresentation,
    InvalidRuntime(RuntimeDescriptorError),
    InvalidServiceProvider,
}

impl AppManifest {
    pub const MAX_DATABASES: usize = 8;

    pub const MAX_SURFACES: usize = 4;

    pub fn new(
        app_id: AppId,
        publisher_id: PublisherId,
        version: AppVersion,
        display_name: impl Into<String>,
        runtime: RuntimeDescriptor,
    ) -> Result<Self, AppManifestError> {
        let display_name = display_name.into();

        let display_name = display_name.trim();

        if display_name.is_empty() {
            return Err(AppManifestError::EmptyDisplayName);
        }

        if display_name.chars().count() > 120 {
            return Err(AppManifestError::DisplayNameTooLong);
        }

        runtime
            .validate_services()
            .map_err(AppManifestError::InvalidRuntime)?;

        Ok(Self {
            app_id,
            publisher_id,
            version,
            display_name: display_name.to_owned(),
            runtime,
            service_provider: None,
            lifecycle: RuntimeLifecycle::default(),
            permission_requests: Vec::new(),
            provided_capabilities: Vec::new(),
            contributions: Vec::new(),
            surfaces: Vec::new(),
            event_subscriptions: Vec::new(),
            databases: Vec::new(),
            settings: Vec::new(),
            connectors: Vec::new(),
            oidc_client: None,
            stream_presentation: None,
        })
    }

    pub fn app_id(&self) -> &AppId {
        &self.app_id
    }

    pub fn publisher_id(&self) -> &PublisherId {
        &self.publisher_id
    }

    pub fn version(&self) -> &AppVersion {
        &self.version
    }

    /// Replaces the declared version; used by app updates, which keep the
    /// installation identity but move the manifest forward.
    pub fn set_version(&mut self, version: AppVersion) {
        self.version = version;
    }

    pub fn display_name(&self) -> &str {
        &self.display_name
    }

    pub fn runtime(&self) -> &RuntimeDescriptor {
        &self.runtime
    }

    pub fn lifecycle(&self) -> RuntimeLifecycle {
        self.lifecycle
    }

    pub fn set_lifecycle(&mut self, lifecycle: RuntimeLifecycle) {
        self.lifecycle = lifecycle;
    }

    pub fn service_provider(&self) -> Option<&ServiceProvider> {
        self.service_provider.as_ref()
    }

    /// Marks the app as a shared service provider. The provider kind must be
    /// declared by one of the app's container services.
    pub fn set_service_provider(
        &mut self,
        provider: ServiceProvider,
    ) -> Result<(), AppManifestError> {
        if !self
            .runtime
            .services()
            .iter()
            .any(|service| service.service_kind() == Some(provider.kind()))
        {
            return Err(AppManifestError::InvalidServiceProvider);
        }
        self.service_provider = Some(provider);
        Ok(())
    }

    pub fn add_permission_request(
        &mut self,
        request: PermissionRequest,
    ) -> Result<(), AppManifestError> {
        if self
            .permission_requests
            .iter()
            .any(|existing| existing.permission() == request.permission())
        {
            return Err(AppManifestError::DuplicatePermissionRequest);
        }

        self.permission_requests.push(request);

        Ok(())
    }

    pub fn permission_requests(&self) -> &[PermissionRequest] {
        &self.permission_requests
    }

    /// Network reach implied by the declared permissions. Without a network
    /// permission in a scope the platform honors, an app gets no outbound
    /// connectivity.
    pub fn network_egress(&self) -> NetworkEgress {
        NetworkEgress::from_permission_ids(
            self.permission_requests
                .iter()
                .filter(|request| {
                    matches!(
                        request.requested_scope(),
                        PermissionScope::UserSelected | PermissionScope::Explicit
                    )
                })
                .map(|request| request.permission().as_str()),
        )
    }

    pub fn add_provided_capability(
        &mut self,
        capability: CapabilityId,
    ) -> Result<(), AppManifestError> {
        if self
            .provided_capabilities
            .iter()
            .any(|existing| existing == &capability)
        {
            return Err(AppManifestError::DuplicateProvidedCapability);
        }

        self.provided_capabilities.push(capability);

        Ok(())
    }

    pub fn provided_capabilities(&self) -> &[CapabilityId] {
        &self.provided_capabilities
    }

    pub fn add_contribution(
        &mut self,
        contribution: ContributionDeclaration,
    ) -> Result<(), AppManifestError> {
        if self
            .contributions
            .iter()
            .any(|existing| existing.id() == contribution.id())
        {
            return Err(AppManifestError::DuplicateContribution);
        }

        self.contributions.push(contribution);

        Ok(())
    }

    pub fn contributions(&self) -> &[ContributionDeclaration] {
        &self.contributions
    }

    pub fn add_surface(&mut self, surface: SurfaceDeclaration) -> Result<(), AppManifestError> {
        if self
            .surfaces
            .iter()
            .any(|existing| existing.id() == surface.id())
        {
            return Err(AppManifestError::DuplicateSurface);
        }
        if self.surfaces.len() >= Self::MAX_SURFACES {
            return Err(AppManifestError::TooManySurfaces);
        }
        self.surfaces.push(surface);
        Ok(())
    }

    pub fn surfaces(&self) -> &[SurfaceDeclaration] {
        &self.surfaces
    }

    pub fn add_event_subscription(&mut self, event: EventName) -> Result<(), AppManifestError> {
        if self
            .event_subscriptions
            .iter()
            .any(|existing| existing == &event)
        {
            return Err(AppManifestError::DuplicateEventSubscription);
        }

        self.event_subscriptions.push(event);

        Ok(())
    }

    pub fn event_subscriptions(&self) -> &[EventName] {
        &self.event_subscriptions
    }

    pub fn add_database(
        &mut self,
        declaration: AppDatabaseDeclaration,
    ) -> Result<(), AppManifestError> {
        if self
            .databases
            .iter()
            .any(|existing| existing.id() == declaration.id())
        {
            return Err(AppManifestError::DuplicateDatabaseDeclaration);
        }

        if self.databases.len() == Self::MAX_DATABASES {
            return Err(AppManifestError::TooManyDatabaseDeclarations);
        }

        self.databases.push(declaration);

        Ok(())
    }

    pub fn databases(&self) -> &[AppDatabaseDeclaration] {
        &self.databases
    }

    pub fn add_setting(&mut self, setting: AppSettingDeclaration) -> Result<(), AppManifestError> {
        if self
            .settings
            .iter()
            .any(|existing| existing.key() == setting.key())
        {
            return Err(AppManifestError::DuplicateSetting);
        }

        if self.settings.len() == settings::MAX_APP_SETTINGS {
            return Err(AppManifestError::TooManySettings);
        }

        self.settings.push(setting);

        Ok(())
    }

    pub fn settings(&self) -> &[AppSettingDeclaration] {
        &self.settings
    }

    pub fn add_connector(
        &mut self,
        connector: ConnectorDeclaration,
    ) -> Result<(), AppManifestError> {
        if self
            .connectors
            .iter()
            .any(|existing| existing.target() == connector.target())
        {
            return Err(AppManifestError::DuplicateConnector);
        }
        self.connectors.push(connector);
        Ok(())
    }

    pub fn connectors(&self) -> &[ConnectorDeclaration] {
        &self.connectors
    }

    pub fn declare_oidc_client(
        &mut self,
        declaration: OidcClientDeclaration,
    ) -> Result<(), AppManifestError> {
        if self.oidc_client.is_some() {
            return Err(AppManifestError::DuplicateOidcClientDeclaration);
        }

        self.oidc_client = Some(declaration);

        Ok(())
    }

    pub fn oidc_client(&self) -> Option<&OidcClientDeclaration> {
        self.oidc_client.as_ref()
    }

    pub fn declare_stream_presentation(
        &mut self,
        presentation: StreamPresentation,
    ) -> Result<(), AppManifestError> {
        if self.stream_presentation.is_some() {
            return Err(AppManifestError::DuplicateStreamPresentation);
        }
        self.stream_presentation = Some(presentation);
        Ok(())
    }

    pub fn stream_presentation(&self) -> Option<&StreamPresentation> {
        self.stream_presentation.as_ref()
    }

    /// System component requirements are resolved by the installer, not by an
    /// app at runtime. Multiple engine implementations may provide the same API.
    pub fn required_system_capabilities(&self) -> impl Iterator<Item = CapabilityId> + '_ {
        self.stream_presentation
            .iter()
            .map(StreamPresentation::required_engine_capability)
    }
}

impl fmt::Display for AppManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyDisplayName => {
                write!(f, "app display name cannot be empty")
            }

            Self::DisplayNameTooLong => {
                write!(f, "app display name cannot exceed 120 characters")
            }
            Self::DuplicatePermissionRequest => {
                write!(
                    f,
                    "app manifest cannot request the same permission more than once"
                )
            }
            Self::DuplicateProvidedCapability => {
                write!(
                    f,
                    "app manifest cannot provide the same capability more than once"
                )
            }

            Self::DuplicateContribution => {
                write!(
                    f,
                    "app manifest cannot declare the same contribution id more than once"
                )
            }

            Self::DuplicateSurface => {
                write!(
                    f,
                    "app manifest cannot declare the same surface id more than once"
                )
            }
            Self::TooManySurfaces => write!(
                f,
                "app manifest cannot declare more than {} surfaces",
                AppManifest::MAX_SURFACES
            ),

            Self::DuplicateEventSubscription => {
                write!(
                    f,
                    "app manifest cannot subscribe to the same event more than once"
                )
            }
            Self::DuplicateDatabaseDeclaration => {
                write!(
                    f,
                    "app manifest cannot declare the same database more than once"
                )
            }
            Self::TooManyDatabaseDeclarations => write!(
                f,
                "app manifest cannot declare more than {} databases",
                AppManifest::MAX_DATABASES
            ),
            Self::DuplicateSetting => {
                write!(f, "app manifest cannot declare the same setting key twice")
            }
            Self::TooManySettings => write!(
                f,
                "app manifest cannot declare more than {} settings",
                settings::MAX_APP_SETTINGS
            ),
            Self::DuplicateConnector => {
                write!(
                    f,
                    "app manifest cannot declare two connectors for the same target"
                )
            }
            Self::DuplicateOidcClientDeclaration => {
                write!(f, "app manifest cannot declare more than one OIDC client")
            }
            Self::DuplicateStreamPresentation => {
                write!(
                    f,
                    "app manifest cannot declare more than one stream presentation"
                )
            }
            Self::InvalidRuntime(error) => {
                write!(f, "app runtime descriptor is invalid: {error}")
            }
            Self::InvalidServiceProvider => {
                write!(
                    f,
                    "app service provider must match a declared container service"
                )
            }
        }
    }
}

impl Error for AppManifestError {}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::CapabilityId;
    use crate::EventName;
    use crate::{CommandAction, ContributionId};
    use crate::{PermissionId, PermissionRequest, PermissionScope};

    use crate::apps::{CommandContributionDeclaration, SearchContributionDeclaration};

    use super::settings::{AppSettingKey, AppSettingKind};
    use crate::AppSettingDeclaration;

    fn database(id: &str) -> AppDatabaseDeclaration {
        AppDatabaseDeclaration::new(crate::AppDatabaseId::parse(id).unwrap())
    }

    #[test]
    fn creates_app_manifest() {
        let app_id = AppId::parse("com.rumahl.notes").unwrap();

        let publisher_id = PublisherId::parse("com.rumahl").unwrap();

        let version = AppVersion::new(1, 4, 2);

        let manifest = AppManifest::new(
            app_id.clone(),
            publisher_id.clone(),
            version,
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        assert_eq!(manifest.app_id(), &app_id);

        assert_eq!(manifest.publisher_id(), &publisher_id);

        assert_eq!(manifest.version(), &AppVersion::new(1, 4, 2,));

        assert_eq!(manifest.display_name(), "Notes");

        assert_eq!(manifest.runtime().kind(), crate::RuntimeKind::Web);
    }

    #[test]
    fn trims_display_name() {
        let manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "   Notes   ",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        assert_eq!(manifest.display_name(), "Notes");
    }

    #[test]
    fn rejects_empty_display_name() {
        let result = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "   ",
            RuntimeDescriptor::web(),
        );

        assert_eq!(result.unwrap_err(), AppManifestError::EmptyDisplayName);
    }

    #[test]
    fn rejects_display_name_longer_than_limit() {
        let result = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "a".repeat(121),
            RuntimeDescriptor::web(),
        );

        assert_eq!(result.unwrap_err(), AppManifestError::DisplayNameTooLong);
    }

    #[test]
    fn app_manifest_starts_without_permission_requests() {
        let manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        assert!(manifest.permission_requests().is_empty());
    }

    #[test]
    fn app_manifest_can_request_permission() {
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        let permission = PermissionId::parse("rumahl.files.read").unwrap();

        manifest
            .add_permission_request(PermissionRequest::new(
                permission.clone(),
                PermissionScope::UserSelected,
                true,
                Some("Open files selected by the user".to_owned()),
            ))
            .unwrap();

        assert_eq!(manifest.permission_requests().len(), 1);

        let request = &manifest.permission_requests()[0];

        assert_eq!(request.permission(), &permission);

        assert_eq!(request.requested_scope(), PermissionScope::UserSelected);

        assert!(request.required());

        assert_eq!(request.reason(), Some("Open files selected by the user"));
    }

    #[test]
    fn rejects_duplicate_permission_request() {
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        let permission = PermissionId::parse("rumahl.files.read").unwrap();

        manifest
            .add_permission_request(PermissionRequest::new(
                permission.clone(),
                PermissionScope::UserSelected,
                true,
                None,
            ))
            .unwrap();

        let result = manifest.add_permission_request(PermissionRequest::new(
            permission,
            PermissionScope::System,
            false,
            None,
        ));

        assert_eq!(
            result.unwrap_err(),
            AppManifestError::DuplicatePermissionRequest
        );
    }

    #[test]
    fn app_manifest_starts_without_provided_capabilities() {
        let manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        assert!(manifest.provided_capabilities().is_empty());
    }

    #[test]
    fn app_manifest_can_provide_capability() {
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        let capability = CapabilityId::parse("rumahl.search.query").unwrap();

        manifest
            .add_provided_capability(capability.clone())
            .unwrap();

        assert_eq!(manifest.provided_capabilities(), &[capability]);
    }

    #[test]
    fn app_manifest_can_provide_multiple_capabilities() {
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        manifest
            .add_provided_capability(CapabilityId::parse("rumahl.search.query").unwrap())
            .unwrap();

        manifest
            .add_provided_capability(CapabilityId::parse("com.rumahl.notes.create-note").unwrap())
            .unwrap();

        assert_eq!(manifest.provided_capabilities().len(), 2);
    }

    #[test]
    fn rejects_duplicate_provided_capability() {
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        let capability = CapabilityId::parse("rumahl.search.query").unwrap();

        manifest
            .add_provided_capability(capability.clone())
            .unwrap();

        let result = manifest.add_provided_capability(capability);

        assert_eq!(
            result.unwrap_err(),
            AppManifestError::DuplicateProvidedCapability
        );
    }

    #[test]
    fn app_manifest_starts_without_contributions() {
        let manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        assert!(manifest.contributions().is_empty());
    }

    #[test]
    fn app_manifest_can_declare_command_contribution() {
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        manifest
            .add_contribution(
                CommandContributionDeclaration::new(
                    ContributionId::parse("com.rumahl.notes.new-note").unwrap(),
                    "New note",
                    CommandAction::invoke_capability(
                        CapabilityId::parse("com.rumahl.notes.create-note").unwrap(),
                    ),
                )
                .unwrap()
                .into(),
            )
            .unwrap();

        assert_eq!(manifest.contributions().len(), 1);
    }

    #[test]
    fn app_manifest_can_declare_search_contribution() {
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        manifest
            .add_contribution(
                SearchContributionDeclaration::new(
                    ContributionId::parse("com.rumahl.notes.search").unwrap(),
                    CapabilityId::parse("rumahl.search.query").unwrap(),
                )
                .into(),
            )
            .unwrap();

        assert_eq!(manifest.contributions().len(), 1);
    }

    #[test]
    fn rejects_duplicate_contribution_id_across_types() {
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        let id = ContributionId::parse("com.rumahl.notes.primary").unwrap();

        manifest
            .add_contribution(
                CommandContributionDeclaration::new(
                    id.clone(),
                    "Open Notes",
                    CommandAction::open_app(AppId::parse("com.rumahl.notes").unwrap()),
                )
                .unwrap()
                .into(),
            )
            .unwrap();

        let result = manifest.add_contribution(
            SearchContributionDeclaration::new(
                id,
                CapabilityId::parse("rumahl.search.query").unwrap(),
            )
            .into(),
        );

        assert_eq!(result.unwrap_err(), AppManifestError::DuplicateContribution);
    }

    #[test]
    fn app_manifest_starts_without_event_subscriptions() {
        let manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        assert!(manifest.event_subscriptions().is_empty());
    }

    #[test]
    fn app_manifest_can_subscribe_to_event() {
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        let event = EventName::parse("rumahl.files.changed").unwrap();

        manifest.add_event_subscription(event.clone()).unwrap();

        assert_eq!(manifest.event_subscriptions(), &[event]);
    }

    #[test]
    fn app_manifest_can_subscribe_to_multiple_events() {
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        manifest
            .add_event_subscription(EventName::parse("rumahl.files.changed").unwrap())
            .unwrap();

        manifest
            .add_event_subscription(EventName::parse("rumahl.apps.installed").unwrap())
            .unwrap();

        assert_eq!(manifest.event_subscriptions().len(), 2);
    }

    #[test]
    fn rejects_duplicate_event_subscription() {
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        let event = EventName::parse("rumahl.files.changed").unwrap();

        manifest.add_event_subscription(event.clone()).unwrap();

        let result = manifest.add_event_subscription(event);

        assert_eq!(
            result.unwrap_err(),
            AppManifestError::DuplicateEventSubscription
        );
    }

    #[test]
    fn databases_are_optional_and_use_logical_ids() {
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        assert!(manifest.databases().is_empty());

        manifest.add_database(database("primary")).unwrap();

        assert_eq!(manifest.databases()[0].id().as_str(), "primary");
    }

    #[test]
    fn rejects_duplicate_and_excessive_database_declarations() {
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();
        manifest.add_database(database("primary")).unwrap();

        assert_eq!(
            manifest.add_database(database("primary")).unwrap_err(),
            AppManifestError::DuplicateDatabaseDeclaration
        );

        for index in 1..AppManifest::MAX_DATABASES {
            manifest
                .add_database(database(&format!("database-{index}")))
                .unwrap();
        }

        assert_eq!(
            manifest.add_database(database("overflow")).unwrap_err(),
            AppManifestError::TooManyDatabaseDeclarations
        );
    }

    #[test]
    fn settings_are_optional_and_deduplicated() {
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();
        assert!(manifest.settings().is_empty());

        let setting = AppSettingDeclaration::new(
            AppSettingKey::parse("server.url").unwrap(),
            "Server URL",
            AppSettingKind::Text,
        )
        .unwrap();
        manifest.add_setting(setting.clone()).unwrap();
        assert_eq!(manifest.settings()[0].title(), "Server URL");

        assert_eq!(
            manifest.add_setting(setting).unwrap_err(),
            AppManifestError::DuplicateSetting
        );
    }
}
