pub mod accounts;
pub mod app_operations;
pub mod apps;
pub mod capabilities;
pub mod context;
pub mod contributions;
pub mod databases;
pub mod events;
pub mod identity;
pub mod network;
pub mod permissions;
pub mod persistence;
pub mod platform;
pub mod policies;

pub use policies::{
    DEFAULT_APP_STORAGE_QUOTA_BYTES, DEFAULT_MAX_FILE_BYTES, DEFAULT_PASSWORD_ATTEMPT_LIMIT,
    DEFAULT_PASSWORD_LOCKOUT_SECONDS, DEFAULT_PASSWORD_MIN_LENGTH, DEFAULT_PERSONAL_QUOTA_BYTES,
    DEFAULT_SESSION_SECONDS, PolicyAssignment, PolicyDefault, PolicyDefinition, PolicyKey,
    MAX_PERSONAL_FILE_BYTES, UNLIMITED_QUOTA_BYTES,
    PolicyKeyError, PolicyKind, PolicySubject, PolicyValue, policy_catalog, policy_definition,
    resolve_device_policy, resolve_policy, validate_assignment,
};
pub mod resources;
pub mod runtime;
pub mod secrets;
pub mod weather;

pub use accounts::{
    AccountRegistry, AccountRegistryError, AccountSession, AccountSessionError,
    AccountSessionRegistry, AccountSessionRegistryError, AccountState, AccountStateError,
    AccountStateRepository, AccountStatus, AccountUsername, AccountUsernameError, LocalAccount,
    LocalAccountError, UnixTimestamp, UnixTimestampError,
};

pub use app_operations::{
    AppOperation, AppOperationError, AppOperationId, AppOperationIdError, AppOperationKind,
    AppOperationPhase, AppOperationRepository, AppOperationResource, AppOperationResourceState,
    AppOperationStep, activates_at_install,
};

pub use apps::{
    APP_NETWORK_PERMISSION, AppLifecycle, AppLifecycleError, AppManifest, AppManifestError,
    AppManifestValidationError, AppManifestValidator, AppSettingDeclaration, AppSettingDefault,
    AppSettingError,
    AppSettingKey, AppSettingKind, AppSettingOption, AppUninstallResult, AppVersion,
    AppVersionError, CommandContributionDeclaration, CommandContributionDeclarationError,
    ConnectorDeclaration, ConnectorTarget, ConnectorTargetError, ContributionDeclaration,
    InstalledApp, InstalledAppError, InstalledAppRegistry, InstalledAppRegistryError,
    MAX_APP_SETTINGS, OidcCallbackPath, OidcCallbackPathError, OidcClientDeclaration,
    OidcClientDeclarationError, OidcClientType, OidcScope, PlatformDeregistrationReport,
    PlatformRegistrar, PlatformRegistrarError, PlatformRegistration, PlatformRegistrationError,
    PreferredStreamSize, RESERVED_SYSTEM_CAPABILITIES, RuntimeLifecycle,
    STREAMING_ENGINE_CAPABILITY, SearchContributionDeclaration, StreamPresentation,
    StreamPresentationError, SurfaceDeclaration, SurfaceIcon, SurfaceKind, SurfacePlacement,
    SurfaceSize, SurfaceSlot, SurfaceTone, SystemAppKind, SystemAppKindParseError,
    is_reserved_system_capability, is_system_publisher, system_component_for_capability,
};

pub use context::{CorrelationId, CorrelationIdError, OperationContext};

pub use databases::{
    AppDatabaseBinding, AppDatabaseDeclaration, AppDatabaseId, AppDatabaseIdError,
    AppDatabaseInstallationState, AppDatabaseProvider, AppDatabaseRegistry,
    AppDatabaseRegistryError,
};

pub use identity::{
    AppId, AppIdError, AppIdentity, GroupId, GroupIdError, Identity, InstallationId,
    InstallationIdError, PublisherId, PublisherIdError, ServiceId, ServiceIdError, ServiceIdentity,
    SessionId, SessionIdError, UserId, UserIdError, UserIdentity,
};

pub use resources::{
    ResourceKey, ResourceKeyError, ResourceKind, ResourceKindError, ResourceNamespace,
    ResourceNamespaceError, ResourceRef,
};

pub use secrets::{
    SecretId, SecretIdError, SecretPurpose, SecretPurposeError, SecretRecord, SecretStore,
    SecretValue, SecretValueError,
};

pub use weather::{
    MAX_ACTIVE_WARNINGS, MAX_WARNINGS_PER_SOURCE, OS_WARNING_SOURCE_ID, WEATHER_WARNING_CAPABILITY,
    WarningLevel, WarningLogAction, WarningSource, WeatherWarning, WeatherWarningDraft,
    WeatherWarningError, WeatherWarningLogEntry, WeatherWarningRepository,
    valid_warning_source_name,
};

pub use runtime::{
    AppRuntimeInstallationState, AppRuntimeProvider, ContainerCapability, ContainerDevice,
    ContainerEndpoint, ContainerEndpointProtocol, ContainerEnvironment, ContainerEnvironmentError,
    ContainerEnvironmentName, ContainerEnvironmentNameError, ContainerEnvironmentValue,
    ContainerHttpEndpoint, ContainerHttpEndpointError, ContainerImageReference,
    ContainerImageReferenceError, ContainerNetwork, ContainerPath, ContainerPathError,
    ContainerPort, ContainerPortProtocol, ContainerService, ContainerServiceError, ContainerSysctl,
    ContainerUser, ContainerVolume, MAX_COMMAND_ARGUMENT_BYTES, MAX_COMMAND_ARGUMENTS,
    MAX_CONTAINER_PATH_BYTES, MAX_ENDPOINT_PATH_LENGTH, MAX_ENVIRONMENT,
    MAX_ENVIRONMENT_VALUE_BYTES, MAX_NATIVE_ABI_LENGTH, MAX_SERVICES, NativeArtifact,
    NativeArtifactError, PackagePath, PackagePathError, ProviderRuntimeAdapter, RuntimeAdapter,
    RuntimeAdapterError, RuntimeAdapterRegistry, RuntimeAdapterRegistryError,
    RuntimeCapabilityExecution, RuntimeCapabilityResult, RuntimeChannel, RuntimeChannelError,
    RuntimeChannelRegistry, RuntimeController, RuntimeDescriptor, RuntimeDescriptorError,
    RuntimeEndpointId, RuntimeEndpointIdError, RuntimeEntrypoint, RuntimeEntrypointId,
    RuntimeEntrypointIdError, RuntimeEntrypointKind, RuntimeEntrypointTarget, RuntimeEvent,
    RuntimeKind, RuntimeLogLine, RuntimeLogPage, RuntimeLogQuery, RuntimeRouter,
    RuntimeProgressReporter, RuntimeRoutingError, RuntimeStatus, RuntimeUsage,
    ServiceIsolation, ServiceProvider, ServiceSharing, ServiceSharingEnv,
    native_abi_matches_host,
};

pub use permissions::{
    ACCOUNTS_PERMISSION, AuthorizationDecision, AuthorizationDenyReason, AuthorizationEngine,
    AuthorizationRequest, BACKGROUND_PERMISSION, BADGE_PERMISSION, BLUETOOTH_PERMISSION,
    CAMERA_PERMISSION, CAPABILITIES_PERMISSION, CLIPBOARD_PERMISSION, EMERGENCY_PERMISSION,
    FILES_READ_PERMISSION, FILES_WRITE_PERMISSION, GrantAuthority, GrantAuthorityError, GrantId,
    GrantIdError, GrantIssuerPolicy, GrantIssuerPolicyError, GrantValidity, INFO_PERMISSION,
    InMemoryGrantStore, LOCAL_FILES_PERMISSION, LOCATION_PERMISSION, MICROPHONE_PERMISSION,
    NETWORK_INTERNAL_PERMISSION, NETWORK_PERMISSION, NETWORK_PRIVATE_PERMISSION,
    NOTIFICATION_PERMISSION, OsPermission, OsPermissionCatalogError, POWER_PERMISSION,
    PRINTING_PERMISSION, PermissionGrant, PermissionGrantError, PermissionId, PermissionIdError,
    PermissionRequest, PermissionScope, SETTINGS_PERMISSION, STARTUP_PERMISSION, THEME_PERMISSION,
    USB_PERMISSION, UserRole, WARNINGS_PERMISSION, WINDOW_PERMISSION, is_files_permission,
    os_permission_catalog, os_permission_catalog_validate,
};

pub use persistence::{
    InstalledAppSnapshot, PLATFORM_SNAPSHOT_VERSION, PermissionGrantSnapshot, PlatformLoadError,
    PlatformPersistence, PlatformRecovery, PlatformRecoveryError, PlatformRecoveryReport,
    PlatformSnapshot, PlatformSnapshotRepository,
};

pub use capabilities::{
    CapabilityAccessRegistry, CapabilityAccessRegistryError, CapabilityAccessRule,
    CapabilityAccessRuleError, CapabilityDispatchError, CapabilityDispatchOutcome,
    CapabilityDispatcher, CapabilityExecution, CapabilityId, CapabilityIdError,
    CapabilityInvocation, CapabilityInvocationError, CapabilityInvocationOutcome,
    CapabilityInvoker, CapabilityProvider, CapabilityProviderError, CapabilityRegistry,
    CapabilityRegistryBuildError, CapabilityRegistryError, build_capability_registries,
};

pub use contributions::{
    CommandAction, CommandContribution, CommandContributionError, CommandRegistry,
    CommandRegistryError, Contribution, ContributionError, ContributionId, ContributionIdError,
    ContributionKind, ContributionKindError, ContributionRegistry, ContributionRegistryError,
    SearchContribution, SearchProviderResolutionError, SearchProviderResolver, SearchRegistry,
    SearchRegistryError,
};

pub use events::{
    EventBus, EventBusError, EventDelivery, EventEnvelope, EventId, EventName, EventNameError,
    EventSubscription, EventSubscriptionError,
};

pub use platform::{
    AuditAction, AuditActor, AuditError, AuditEvent, AuditLog, AuditOutcome, AuditQuery,
    MAX_TARGET_BYTES, NewAuditEvent, OsMode, OsModeError, OsModePolicy, OsModeRepository,
    OsModeSettings, OsModeStoreError, PlatformState,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_explicit_file_permission_grant() {
        let app = AppIdentity::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            InstallationId::new(),
            PublisherId::parse("com.rumahl").unwrap(),
        );

        let file = ResourceRef::new(
            ResourceNamespace::parse("rumahl.files").unwrap(),
            ResourceKind::parse("file").unwrap(),
            ResourceKey::parse("note.md").unwrap(),
        );

        let subject = app.clone().into();

        let grant = PermissionGrant::new(
            subject,
            PermissionId::parse("rumahl.files.read").unwrap(),
            PermissionScope::Explicit,
            vec![file.clone()],
            app.into(),
        )
        .unwrap();

        assert_eq!(grant.permission().as_str(), "rumahl.files.read");

        assert_eq!(grant.resources(), &[file]);
    }
}

mod shell_preferences;
pub use shell_preferences::{
    BrowserProfileId, DEFAULT_THEME_ID, PreferenceScope, ShellMode, ShellPreferenceUpdate,
    ShellPreferences, ShellPreferencesError, ShellPreferencesRepository, valid_theme_id,
};
mod workspace;
pub use workspace::{WorkspacePreferences, WorkspaceRepository};
mod personal_files;
pub use personal_files::{FileError, PersonalFile, PersonalFiles, personal_path_segments};
