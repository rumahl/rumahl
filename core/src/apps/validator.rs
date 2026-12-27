use std::error::Error;
use std::fmt;

use crate::{
    CapabilityId, ContributionId, OidcClientType, OsPermissionCatalogError, PermissionScope,
    RuntimeDescriptorError, RuntimeEntrypointId, RuntimeEntrypointKind, RuntimeKind,
    os_permission_catalog_validate,
};

use super::{
    AppManifest, ContributionDeclaration, RuntimeLifecycle, SystemAppKind,
    is_reserved_system_capability, is_system_publisher,
};

#[derive(Debug, Default, Clone, Copy)]
pub struct AppManifestValidator;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppManifestValidationError {
    MissingRuntimeEntrypoint {
        runtime: RuntimeKind,
        required: RuntimeEntrypointKind,
    },
    NativeRuntimeUnsupported,
    NativeOidcUnsupported,
    NativeDatabaseUnsupported,
    MultipleNativeArtifacts,
    MultipleContainerArtifacts,
    MultipleContainerEndpoints,
    InvalidRuntime(RuntimeDescriptorError),
    SystemAppRequiresSystemPublisher,
    SystemServiceRequiresAlwaysOn,
    ReservedCapabilityRequiresSystemApp(CapabilityId),
    AlwaysOnRequiresServiceRuntime(RuntimeKind),
    ConnectorEntrypointMissing(RuntimeEntrypointId),
    ConnectorEntrypointIncompatible(RuntimeEntrypointId),
    StreamRequiresContainerRuntime(RuntimeKind),
    StreamEntrypointMissing(RuntimeEntrypointId),
    StreamEntrypointIncompatible(RuntimeEntrypointId),
    SearchCapabilityNotProvided {
        contribution: ContributionId,
        capability: CapabilityId,
    },
    /// The manifest requested an OS-owned permission the platform does not
    /// define. Such a request can never be granted.
    UnknownOsPermission {
        permission: String,
    },
    /// The manifest requested a known OS-owned permission in a scope the
    /// platform does not honor for it.
    OsPermissionScopeNotAllowed {
        permission: String,
        scope: PermissionScope,
    },
    OidcClientTypeIncompatible {
        runtime: RuntimeKind,
        client_type: OidcClientType,
    },
    OidcCallbackEntrypointMissing(RuntimeEntrypointId),
    OidcCallbackEntrypointIncompatible {
        runtime: RuntimeKind,
        entrypoint: RuntimeEntrypointId,
        kind: RuntimeEntrypointKind,
    },
    SurfaceEntrypointMissing(ContributionId, RuntimeEntrypointId),
    SurfaceEntrypointIncompatible {
        contribution: ContributionId,
        runtime: RuntimeKind,
        entrypoint: RuntimeEntrypointId,
        kind: RuntimeEntrypointKind,
    },
}

impl AppManifestValidator {
    pub fn new() -> Self {
        Self
    }

    pub fn validate(&self, manifest: &AppManifest) -> Result<(), AppManifestValidationError> {
        manifest
            .runtime()
            .validate_services()
            .map_err(AppManifestValidationError::InvalidRuntime)?;
        self.validate_runtime(manifest)?;
        self.validate_system(manifest)?;
        if manifest.runtime().kind() == RuntimeKind::Native && !manifest.databases().is_empty() {
            return Err(AppManifestValidationError::NativeDatabaseUnsupported);
        }
        self.validate_lifecycle(manifest)?;
        self.validate_connectors(manifest)?;
        self.validate_stream_presentation(manifest)?;
        self.validate_oidc(manifest)?;
        self.validate_surfaces(manifest)?;
        self.validate_permission_requests(manifest)?;

        for contribution in manifest.contributions() {
            self.validate_contribution(manifest, contribution)?;
        }

        Ok(())
    }

    /// OS-owned permission ids are a contract: an app can only request what the
    /// platform catalog defines, in a scope the platform actually honors.
    /// Third-party permissions in a publisher namespace pass through.
    fn validate_permission_requests(
        &self,
        manifest: &AppManifest,
    ) -> Result<(), AppManifestValidationError> {
        for request in manifest.permission_requests() {
            match os_permission_catalog_validate(request) {
                Ok(()) => continue,
                Err(OsPermissionCatalogError::UnknownPermission { permission }) => {
                    return Err(AppManifestValidationError::UnknownOsPermission { permission });
                }
                Err(OsPermissionCatalogError::ScopeNotAllowed { permission, scope }) => {
                    return Err(AppManifestValidationError::OsPermissionScopeNotAllowed {
                        permission,
                        scope,
                    });
                }
            }
        }

        Ok(())
    }

    fn validate_surfaces(&self, manifest: &AppManifest) -> Result<(), AppManifestValidationError> {
        // Tier B surfaces run in an isolated frame on the app origin. The
        // declaration names an entrypoint; it never carries a URL or path.
        let runtime = manifest.runtime();
        if runtime.kind() == RuntimeKind::Native && !manifest.surfaces().is_empty() {
            return Err(AppManifestValidationError::NativeRuntimeUnsupported);
        }
        // A Tier B surface is a static web asset served by the shell's frame
        // resolver. Container endpoints and native code are not frame targets.
        let expected_kind = RuntimeEntrypointKind::WebAsset;

        for surface in manifest.surfaces() {
            let Some(id) = surface.entrypoint() else {
                continue;
            };
            let entrypoint = runtime.entrypoint(id).ok_or_else(|| {
                AppManifestValidationError::SurfaceEntrypointMissing(
                    surface.id().clone(),
                    id.clone(),
                )
            })?;
            if entrypoint.kind() != expected_kind {
                return Err(AppManifestValidationError::SurfaceEntrypointIncompatible {
                    contribution: surface.id().clone(),
                    runtime: runtime.kind(),
                    entrypoint: entrypoint.id().clone(),
                    kind: entrypoint.kind(),
                });
            }
        }

        Ok(())
    }

    fn validate_lifecycle(&self, manifest: &AppManifest) -> Result<(), AppManifestValidationError> {
        // A continuously running service needs a backend runtime; a static web
        // app (browser-backed) is always on demand.
        if manifest.lifecycle() == RuntimeLifecycle::AlwaysOn
            && !matches!(
                manifest.runtime().kind(),
                RuntimeKind::Container | RuntimeKind::Native
            )
        {
            return Err(AppManifestValidationError::AlwaysOnRequiresServiceRuntime(
                manifest.runtime().kind(),
            ));
        }
        Ok(())
    }

    fn validate_connectors(
        &self,
        manifest: &AppManifest,
    ) -> Result<(), AppManifestValidationError> {
        // A connector bundle is a container artifact of the same app.
        for connector in manifest.connectors() {
            let entrypoint = manifest
                .runtime()
                .entrypoint(connector.entrypoint())
                .ok_or_else(|| {
                    AppManifestValidationError::ConnectorEntrypointMissing(
                        connector.entrypoint().clone(),
                    )
                })?;
            if entrypoint.kind() != RuntimeEntrypointKind::ContainerArtifact {
                return Err(AppManifestValidationError::ConnectorEntrypointIncompatible(
                    connector.entrypoint().clone(),
                ));
            }
        }
        Ok(())
    }

    fn validate_stream_presentation(
        &self,
        manifest: &AppManifest,
    ) -> Result<(), AppManifestValidationError> {
        let Some(stream) = manifest.stream_presentation() else {
            return Ok(());
        };
        let runtime = manifest.runtime();
        if runtime.kind() == RuntimeKind::Upstream {
            // The rootfs installer resolves the executable; the stream profile
            // only names the stable "main" entrypoint.
            return Ok(());
        }
        let expected = match runtime.kind() {
            RuntimeKind::Container => RuntimeEntrypointKind::ContainerArtifact,
            RuntimeKind::Native if manifest.is_system() => RuntimeEntrypointKind::NativeArtifact,
            kind => {
                return Err(AppManifestValidationError::StreamRequiresContainerRuntime(
                    kind,
                ));
            }
        };
        let entrypoint = runtime.entrypoint(stream.app_entrypoint()).ok_or_else(|| {
            AppManifestValidationError::StreamEntrypointMissing(stream.app_entrypoint().clone())
        })?;
        if entrypoint.kind() != expected {
            return Err(AppManifestValidationError::StreamEntrypointIncompatible(
                entrypoint.id().clone(),
            ));
        }
        Ok(())
    }

    fn validate_oidc(&self, manifest: &AppManifest) -> Result<(), AppManifestValidationError> {
        let Some(declaration) = manifest.oidc_client() else {
            return Ok(());
        };
        let runtime = manifest.runtime();
        let expected_client_type = match runtime.kind() {
            RuntimeKind::Web => OidcClientType::Public,
            RuntimeKind::Container => OidcClientType::Confidential,
            RuntimeKind::Native | RuntimeKind::Upstream => {
                return Err(AppManifestValidationError::NativeOidcUnsupported);
            }
        };

        if declaration.client_type() != expected_client_type {
            return Err(AppManifestValidationError::OidcClientTypeIncompatible {
                runtime: runtime.kind(),
                client_type: declaration.client_type(),
            });
        }

        let entrypoint = runtime
            .entrypoint(declaration.callback_entrypoint())
            .ok_or_else(|| {
                AppManifestValidationError::OidcCallbackEntrypointMissing(
                    declaration.callback_entrypoint().clone(),
                )
            })?;
        let expected_kind = match runtime.kind() {
            RuntimeKind::Web => RuntimeEntrypointKind::WebAsset,
            RuntimeKind::Container => RuntimeEntrypointKind::Endpoint,
            RuntimeKind::Native | RuntimeKind::Upstream => {
                return Err(AppManifestValidationError::NativeOidcUnsupported);
            }
        };

        if entrypoint.kind() != expected_kind {
            return Err(
                AppManifestValidationError::OidcCallbackEntrypointIncompatible {
                    runtime: runtime.kind(),
                    entrypoint: entrypoint.id().clone(),
                    kind: entrypoint.kind(),
                },
            );
        }

        Ok(())
    }

    fn validate_runtime(&self, manifest: &AppManifest) -> Result<(), AppManifestValidationError> {
        let runtime = manifest.runtime();
        // An upstream app has no package artifact; its signed distribution
        // names the vendor repository and executable instead.
        if runtime.kind() == RuntimeKind::Upstream {
            return Ok(());
        }

        let required = match runtime.kind() {
            RuntimeKind::Web => RuntimeEntrypointKind::WebAsset,
            RuntimeKind::Container => RuntimeEntrypointKind::ContainerArtifact,
            RuntimeKind::Native => {
                if !manifest.is_system() {
                    return Err(AppManifestValidationError::NativeRuntimeUnsupported);
                }
                RuntimeEntrypointKind::NativeArtifact
            }
            RuntimeKind::Upstream => return Ok(()),
        };

        if runtime.kind() == RuntimeKind::Container && runtime.has_services() {
            // A container stack declares its images as services instead of a
            // package-embedded artifact. `validate_services` checks that every
            // endpoint maps to a service.
        } else if !runtime
            .entrypoints()
            .iter()
            .any(|entrypoint| entrypoint.kind() == required)
        {
            return Err(AppManifestValidationError::MissingRuntimeEntrypoint {
                runtime: runtime.kind(),
                required,
            });
        }

        if runtime.kind() == RuntimeKind::Container
            && runtime
                .entrypoints()
                .iter()
                .filter(|entrypoint| entrypoint.kind() == RuntimeEntrypointKind::ContainerArtifact)
                .count()
                > 1
        {
            return Err(AppManifestValidationError::MultipleContainerArtifacts);
        }
        if runtime.kind() == RuntimeKind::Native
            && runtime
                .entrypoints()
                .iter()
                .filter(|entrypoint| entrypoint.kind() == RuntimeEntrypointKind::NativeArtifact)
                .count()
                > 1
        {
            return Err(AppManifestValidationError::MultipleNativeArtifacts);
        }
        if runtime
            .entrypoints()
            .iter()
            .filter(|entrypoint| entrypoint.target().http_endpoint().is_some())
            .count()
            > 1
        {
            return Err(AppManifestValidationError::MultipleContainerEndpoints);
        }
        Ok(())
    }

    fn validate_system(&self, manifest: &AppManifest) -> Result<(), AppManifestValidationError> {
        match manifest.system_kind() {
            None => {
                for capability in manifest.provided_capabilities() {
                    if is_reserved_system_capability(capability) {
                        return Err(
                            AppManifestValidationError::ReservedCapabilityRequiresSystemApp(
                                capability.clone(),
                            ),
                        );
                    }
                }
            }
            Some(kind) => {
                if !is_system_publisher(manifest.publisher_id()) {
                    return Err(AppManifestValidationError::SystemAppRequiresSystemPublisher);
                }
                if kind == SystemAppKind::Service
                    && manifest.lifecycle() != RuntimeLifecycle::AlwaysOn
                {
                    return Err(AppManifestValidationError::SystemServiceRequiresAlwaysOn);
                }
            }
        }
        Ok(())
    }

    fn validate_contribution(
        &self,
        manifest: &AppManifest,
        contribution: &ContributionDeclaration,
    ) -> Result<(), AppManifestValidationError> {
        match contribution {
            ContributionDeclaration::Command(_) => Ok(()),

            ContributionDeclaration::Search(search) => {
                if manifest
                    .provided_capabilities()
                    .iter()
                    .any(|capability| capability == search.capability())
                {
                    return Ok(());
                }

                Err(AppManifestValidationError::SearchCapabilityNotProvided {
                    contribution: search.id().clone(),
                    capability: search.capability().clone(),
                })
            }
        }
    }
}

impl fmt::Display for AppManifestValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingRuntimeEntrypoint { runtime, required } => {
                write!(
                    f,
                    "runtime '{runtime:?}' requires an entrypoint of kind '{required:?}'"
                )
            }

            Self::NativeRuntimeUnsupported => {
                write!(
                    f,
                    "native runtime is reserved for signed system apps and system services"
                )
            }

            Self::NativeOidcUnsupported => {
                write!(f, "a native app cannot declare an OIDC client")
            }

            Self::NativeDatabaseUnsupported => {
                write!(f, "a native app cannot declare an app database")
            }

            Self::MultipleNativeArtifacts => {
                write!(f, "a native app must declare exactly one native artifact")
            }

            Self::MultipleContainerArtifacts => {
                write!(
                    f,
                    "a container app must declare exactly one container artifact"
                )
            }

            Self::MultipleContainerEndpoints => {
                write!(f, "a container app must declare at most one HTTP endpoint")
            }

            Self::InvalidRuntime(error) => {
                write!(f, "runtime descriptor is invalid: {error}")
            }

            Self::SystemAppRequiresSystemPublisher => write!(
                f,
                "system apps and services must be published by com.rumahl"
            ),

            Self::SystemServiceRequiresAlwaysOn => {
                write!(f, "a system service must use the always-on lifecycle")
            }

            Self::ReservedCapabilityRequiresSystemApp(capability) => write!(
                f,
                "reserved system capability '{capability}' requires a system app declaration"
            ),

            Self::AlwaysOnRequiresServiceRuntime(runtime) => write!(
                f,
                "an always-on lifecycle requires a container or native runtime, found '{runtime:?}'"
            ),

            Self::ConnectorEntrypointMissing(entrypoint) => write!(
                f,
                "connector references missing runtime entrypoint '{entrypoint}'"
            ),
            Self::ConnectorEntrypointIncompatible(entrypoint) => write!(
                f,
                "connector entrypoint '{entrypoint}' is not a container artifact"
            ),

            Self::StreamRequiresContainerRuntime(runtime) => write!(
                f,
                "stream presentation requires a container runtime, found '{runtime:?}'"
            ),
            Self::StreamEntrypointMissing(entrypoint) => write!(
                f,
                "stream presentation references missing app entrypoint '{entrypoint}'"
            ),
            Self::StreamEntrypointIncompatible(entrypoint) => write!(
                f,
                "stream presentation entrypoint '{entrypoint}' is not a container artifact"
            ),

            Self::SearchCapabilityNotProvided {
                contribution,
                capability,
            } => {
                write!(
                    f,
                    "search contribution '{contribution}' references capability '{capability}' that the app does not provide"
                )
            }
            Self::UnknownOsPermission { permission } => write!(
                f,
                "permission '{permission}' is not defined by the OS permission catalog"
            ),
            Self::OsPermissionScopeNotAllowed { permission, scope } => write!(
                f,
                "permission '{permission}' cannot be requested with scope '{scope:?}'"
            ),
            Self::OidcClientTypeIncompatible {
                runtime,
                client_type,
            } => write!(
                f,
                "OIDC client type '{client_type:?}' is incompatible with runtime '{runtime:?}'"
            ),
            Self::OidcCallbackEntrypointMissing(entrypoint) => write!(
                f,
                "OIDC callback references missing runtime entrypoint '{entrypoint}'"
            ),
            Self::OidcCallbackEntrypointIncompatible {
                runtime,
                entrypoint,
                kind,
            } => write!(
                f,
                "OIDC callback entrypoint '{entrypoint}' of kind '{kind:?}' is incompatible with runtime '{runtime:?}'"
            ),
            Self::SurfaceEntrypointMissing(contribution, entrypoint) => write!(
                f,
                "surface '{contribution}' references missing runtime entrypoint '{entrypoint}'"
            ),
            Self::SurfaceEntrypointIncompatible {
                contribution,
                runtime,
                entrypoint,
                kind,
            } => write!(
                f,
                "surface '{contribution}' entrypoint '{entrypoint}' of kind '{kind:?}' is incompatible with runtime '{runtime:?}'"
            ),
        }
    }
}

impl Error for AppManifestValidationError {}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::{
        AppId, AppVersion, CapabilityId, CommandAction, CommandContributionDeclaration,
        ConnectorDeclaration, ConnectorTarget, ContributionId, OidcCallbackPath,
        OidcClientDeclaration, OidcScope, PackagePath, PermissionId, PermissionRequest,
        PermissionScope, PublisherId, RuntimeDescriptor, RuntimeEndpointId, RuntimeEntrypoint,
        RuntimeEntrypointId, STREAMING_ENGINE_CAPABILITY, SearchContributionDeclaration,
        StreamPresentation, SurfaceDeclaration, SurfaceIcon, SurfaceKind, SurfacePlacement,
        SurfaceSize, SurfaceSlot, SurfaceTone,
    };

    fn surface(entrypoint: Option<&str>) -> SurfaceDeclaration {
        SurfaceDeclaration::new(
            ContributionId::parse("com.rumahl.notes.desktop").unwrap(),
            SurfaceSlot::Desktop,
            SurfaceKind::Companion,
            SurfaceSize::Medium,
            SurfacePlacement::BottomRight,
            SurfaceTone::Accent,
            SurfaceIcon::Pulse,
        )
        .with_entrypoint(entrypoint.map(|value| RuntimeEntrypointId::parse(value).unwrap()))
    }

    fn manifest() -> AppManifest {
        let mut runtime = RuntimeDescriptor::web();

        runtime
            .add_entrypoint(RuntimeEntrypoint::web_asset(
                RuntimeEntrypointId::parse("main").unwrap(),
                PackagePath::parse("frontend/index.html").unwrap(),
            ))
            .unwrap();

        AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            runtime,
        )
        .unwrap()
    }

    #[test]
    fn accepts_manifest_without_contributions() {
        let manifest = manifest();

        let validator = AppManifestValidator::new();

        assert!(validator.validate(&manifest).is_ok());
    }

    #[test]
    fn cataloged_files_permissions_validate() {
        let mut manifest = manifest();
        manifest
            .add_permission_request(PermissionRequest::new(
                PermissionId::parse("rumahl.files.read").unwrap(),
                PermissionScope::UserSelected,
                false,
                Some("Open files the user selected".to_owned()),
            ))
            .unwrap();
        manifest
            .add_permission_request(PermissionRequest::new(
                PermissionId::parse("rumahl.files.write").unwrap(),
                PermissionScope::Explicit,
                false,
                Some("Save back to the selected file".to_owned()),
            ))
            .unwrap();

        assert!(AppManifestValidator::new().validate(&manifest).is_ok());
    }

    #[test]
    fn unknown_files_permission_is_rejected() {
        let mut manifest = manifest();
        manifest
            .add_permission_request(PermissionRequest::new(
                PermissionId::parse("rumahl.files.delete").unwrap(),
                PermissionScope::Explicit,
                false,
                None,
            ))
            .unwrap();

        assert_eq!(
            AppManifestValidator::new().validate(&manifest),
            Err(AppManifestValidationError::UnknownOsPermission {
                permission: "rumahl.files.delete".to_owned()
            })
        );
    }

    #[test]
    fn files_permission_in_an_unhonored_scope_is_rejected() {
        let mut manifest = manifest();
        manifest
            .add_permission_request(PermissionRequest::new(
                PermissionId::parse("rumahl.files.read").unwrap(),
                PermissionScope::UserOwn,
                true,
                None,
            ))
            .unwrap();

        assert_eq!(
            AppManifestValidator::new().validate(&manifest),
            Err(AppManifestValidationError::OsPermissionScopeNotAllowed {
                permission: "rumahl.files.read".to_owned(),
                scope: PermissionScope::UserOwn,
            })
        );
    }

    #[test]
    fn third_party_permissions_are_not_catalog_checked() {
        let mut manifest = manifest();
        manifest
            .add_permission_request(PermissionRequest::new(
                PermissionId::parse("com.rumahl.notes.export").unwrap(),
                PermissionScope::UserOwn,
                false,
                None,
            ))
            .unwrap();

        assert!(AppManifestValidator::new().validate(&manifest).is_ok());
    }

    #[test]
    fn always_on_lifecycle_requires_a_container_runtime() {
        let mut manifest = manifest();
        manifest.set_lifecycle(RuntimeLifecycle::AlwaysOn);

        assert_eq!(
            AppManifestValidator::new().validate(&manifest),
            Err(AppManifestValidationError::AlwaysOnRequiresServiceRuntime(
                RuntimeKind::Web
            ))
        );
    }

    #[test]
    fn connector_requires_a_container_artifact_entrypoint() {
        let mut incompatible = manifest();
        incompatible
            .add_connector(ConnectorDeclaration::new(
                ConnectorTarget::parse("nextcloud").unwrap(),
                RuntimeEntrypointId::parse("main").unwrap(),
            ))
            .unwrap();
        assert_eq!(
            AppManifestValidator::new().validate(&incompatible),
            Err(AppManifestValidationError::ConnectorEntrypointIncompatible(
                RuntimeEntrypointId::parse("main").unwrap()
            ))
        );

        let mut missing = manifest();
        missing
            .add_connector(ConnectorDeclaration::new(
                ConnectorTarget::parse("plex").unwrap(),
                RuntimeEntrypointId::parse("bundle").unwrap(),
            ))
            .unwrap();
        assert_eq!(
            AppManifestValidator::new().validate(&missing),
            Err(AppManifestValidationError::ConnectorEntrypointMissing(
                RuntimeEntrypointId::parse("bundle").unwrap()
            ))
        );
    }

    #[test]
    fn rejects_web_runtime_without_asset_entrypoint() {
        let manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            RuntimeDescriptor::web(),
        )
        .unwrap();

        assert_eq!(
            AppManifestValidator::new().validate(&manifest).unwrap_err(),
            AppManifestValidationError::MissingRuntimeEntrypoint {
                runtime: RuntimeKind::Web,
                required: RuntimeEntrypointKind::WebAsset,
            }
        );
    }

    #[test]
    fn rejects_container_runtime_without_artifact_entrypoint() {
        let mut runtime = RuntimeDescriptor::container();

        runtime
            .add_entrypoint(RuntimeEntrypoint::endpoint(
                RuntimeEntrypointId::parse("main").unwrap(),
                RuntimeEndpointId::parse("web").unwrap(),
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

        assert_eq!(
            AppManifestValidator::new().validate(&manifest).unwrap_err(),
            AppManifestValidationError::MissingRuntimeEntrypoint {
                runtime: RuntimeKind::Container,
                required: RuntimeEntrypointKind::ContainerArtifact,
            }
        );
    }

    #[test]
    fn rejects_native_runtime_until_trust_policy_exists() {
        let manifest = AppManifest::new(
            AppId::parse("com.rumahl.native-helper").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Native Helper",
            RuntimeDescriptor::native(),
        )
        .unwrap();

        assert_eq!(
            AppManifestValidator::new().validate(&manifest).unwrap_err(),
            AppManifestValidationError::NativeRuntimeUnsupported
        );
    }

    #[test]
    fn accepts_a_native_system_service_with_a_signed_native_artifact() {
        let mut runtime = RuntimeDescriptor::native();
        runtime
            .add_entrypoint(RuntimeEntrypoint::native_artifact(
                RuntimeEntrypointId::parse("engine").unwrap(),
                PackagePath::parse("runtime/engine").unwrap(),
            ))
            .unwrap();
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.streaming").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Streaming Engine",
            runtime,
        )
        .unwrap();
        manifest
            .declare_system_kind(SystemAppKind::Service)
            .unwrap();
        manifest.set_lifecycle(RuntimeLifecycle::AlwaysOn);
        manifest
            .add_provided_capability(CapabilityId::parse(STREAMING_ENGINE_CAPABILITY).unwrap())
            .unwrap();

        assert!(AppManifestValidator::new().validate(&manifest).is_ok());
    }

    #[test]
    fn system_declarations_require_a_rumahl_publisher_and_always_on_service() {
        let mut runtime = RuntimeDescriptor::native();
        runtime
            .add_entrypoint(RuntimeEntrypoint::native_artifact(
                RuntimeEntrypointId::parse("engine").unwrap(),
                PackagePath::parse("runtime/engine").unwrap(),
            ))
            .unwrap();
        let mut foreign = AppManifest::new(
            AppId::parse("com.example.engine").unwrap(),
            PublisherId::parse("com.example").unwrap(),
            AppVersion::new(1, 0, 0),
            "Engine",
            runtime.clone(),
        )
        .unwrap();
        foreign.declare_system_kind(SystemAppKind::Service).unwrap();
        foreign.set_lifecycle(RuntimeLifecycle::AlwaysOn);
        assert_eq!(
            AppManifestValidator::new().validate(&foreign).unwrap_err(),
            AppManifestValidationError::SystemAppRequiresSystemPublisher
        );

        let mut on_demand = AppManifest::new(
            AppId::parse("com.rumahl.engine").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Engine",
            runtime,
        )
        .unwrap();
        on_demand
            .declare_system_kind(SystemAppKind::Service)
            .unwrap();
        assert_eq!(
            AppManifestValidator::new()
                .validate(&on_demand)
                .unwrap_err(),
            AppManifestValidationError::SystemServiceRequiresAlwaysOn
        );
    }

    #[test]
    fn ordinary_apps_cannot_provide_a_reserved_system_capability() {
        let mut manifest = manifest();
        manifest
            .add_provided_capability(CapabilityId::parse(STREAMING_ENGINE_CAPABILITY).unwrap())
            .unwrap();
        assert_eq!(
            AppManifestValidator::new().validate(&manifest).unwrap_err(),
            AppManifestValidationError::ReservedCapabilityRequiresSystemApp(
                CapabilityId::parse(STREAMING_ENGINE_CAPABILITY).unwrap()
            )
        );
    }

    #[test]
    fn accepts_stream_presentation_on_container_artifact_without_new_runtime_kind() {
        let mut runtime = RuntimeDescriptor::container();
        runtime
            .add_entrypoint(RuntimeEntrypoint::container_artifact(
                RuntimeEntrypointId::parse("browser").unwrap(),
                PackagePath::parse("runtime/browser.oci").unwrap(),
            ))
            .unwrap();
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.browser").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Browser",
            runtime,
        )
        .unwrap();
        manifest
            .declare_stream_presentation(
                StreamPresentation::new(
                    RuntimeEntrypointId::parse("browser").unwrap(),
                    None,
                    Some(30),
                )
                .unwrap(),
            )
            .unwrap();

        assert_eq!(manifest.runtime().kind(), RuntimeKind::Container);
        assert_eq!(
            manifest
                .required_system_capabilities()
                .map(|capability| capability.to_string())
                .collect::<Vec<_>>(),
            vec!["com.rumahl.streaming.v1".to_owned()]
        );
        assert!(AppManifestValidator::new().validate(&manifest).is_ok());
    }

    #[test]
    fn accepts_stream_presentation_on_a_native_system_app_artifact() {
        let mut runtime = RuntimeDescriptor::native();
        runtime
            .add_entrypoint(RuntimeEntrypoint::native_artifact(
                RuntimeEntrypointId::parse("desktop").unwrap(),
                PackagePath::parse("runtime/desktop").unwrap(),
            ))
            .unwrap();
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.streamdemo").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Stream Demo",
            runtime,
        )
        .unwrap();
        manifest.declare_system_kind(SystemAppKind::App).unwrap();
        manifest
            .declare_stream_presentation(
                StreamPresentation::new(
                    RuntimeEntrypointId::parse("desktop").unwrap(),
                    None,
                    Some(30),
                )
                .unwrap(),
            )
            .unwrap();
        assert!(AppManifestValidator::new().validate(&manifest).is_ok());
    }

    #[test]
    fn rejects_stream_presentation_for_web_runtime_and_non_artifact_entrypoint() {
        let mut web = manifest();
        web.declare_stream_presentation(
            StreamPresentation::new(RuntimeEntrypointId::parse("main").unwrap(), None, None)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            AppManifestValidator::new().validate(&web),
            Err(AppManifestValidationError::StreamRequiresContainerRuntime(
                RuntimeKind::Web
            ))
        );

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
        let mut container = AppManifest::new(
            AppId::parse("com.rumahl.browser").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Browser",
            runtime,
        )
        .unwrap();
        container
            .declare_stream_presentation(
                StreamPresentation::new(RuntimeEntrypointId::parse("main").unwrap(), None, None)
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(
            AppManifestValidator::new().validate(&container),
            Err(AppManifestValidationError::StreamEntrypointIncompatible(
                RuntimeEntrypointId::parse("main").unwrap()
            ))
        );
    }

    #[test]
    fn accepts_search_contribution_with_provided_capability() {
        let mut manifest = manifest();

        let capability = CapabilityId::parse("rumahl.search.query").unwrap();

        manifest
            .add_provided_capability(capability.clone())
            .unwrap();

        manifest
            .add_contribution(
                SearchContributionDeclaration::new(
                    ContributionId::parse("com.rumahl.notes.search").unwrap(),
                    capability,
                )
                .into(),
            )
            .unwrap();

        let validator = AppManifestValidator::new();

        assert!(validator.validate(&manifest).is_ok());
    }

    #[test]
    fn rejects_search_contribution_without_provided_capability() {
        let mut manifest = manifest();

        let contribution_id = ContributionId::parse("com.rumahl.notes.search").unwrap();

        let capability = CapabilityId::parse("rumahl.search.query").unwrap();

        manifest
            .add_contribution(
                SearchContributionDeclaration::new(contribution_id.clone(), capability.clone())
                    .into(),
            )
            .unwrap();

        let validator = AppManifestValidator::new();

        assert_eq!(
            validator.validate(&manifest).unwrap_err(),
            AppManifestValidationError::SearchCapabilityNotProvided {
                contribution: contribution_id,
                capability,
            }
        );
    }

    #[test]
    fn command_may_invoke_capability_not_provided_by_app() {
        let mut manifest = manifest();

        manifest
            .add_contribution(
                CommandContributionDeclaration::new(
                    ContributionId::parse("com.rumahl.notes.open-file").unwrap(),
                    "Open file",
                    CommandAction::invoke_capability(
                        CapabilityId::parse("rumahl.files.open").unwrap(),
                    ),
                )
                .unwrap()
                .into(),
            )
            .unwrap();

        let validator = AppManifestValidator::new();

        assert!(validator.validate(&manifest).is_ok());
    }

    #[test]
    fn accepts_public_web_oidc_callback_bound_to_web_entrypoint() {
        let mut manifest = manifest();
        manifest
            .declare_oidc_client(
                OidcClientDeclaration::new(
                    OidcClientType::Public,
                    RuntimeEntrypointId::parse("main").unwrap(),
                    OidcCallbackPath::parse("/oidc/callback").unwrap(),
                    vec![OidcScope::OpenId, OidcScope::Profile],
                )
                .unwrap(),
            )
            .unwrap();

        assert!(AppManifestValidator::new().validate(&manifest).is_ok());
    }

    #[test]
    fn rejects_confidential_client_for_static_web_runtime() {
        let mut manifest = manifest();
        manifest
            .declare_oidc_client(
                OidcClientDeclaration::new(
                    OidcClientType::Confidential,
                    RuntimeEntrypointId::parse("main").unwrap(),
                    OidcCallbackPath::parse("/oidc/callback").unwrap(),
                    vec![OidcScope::OpenId],
                )
                .unwrap(),
            )
            .unwrap();

        assert_eq!(
            AppManifestValidator::new().validate(&manifest).unwrap_err(),
            AppManifestValidationError::OidcClientTypeIncompatible {
                runtime: RuntimeKind::Web,
                client_type: OidcClientType::Confidential,
            }
        );
    }

    #[test]
    fn accepts_confidential_container_callback_bound_to_endpoint() {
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
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.cloud").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Cloud",
            runtime,
        )
        .unwrap();
        manifest
            .declare_oidc_client(
                OidcClientDeclaration::new(
                    OidcClientType::Confidential,
                    RuntimeEntrypointId::parse("main").unwrap(),
                    OidcCallbackPath::parse("/apps/oidc/callback").unwrap(),
                    vec![OidcScope::OpenId, OidcScope::Profile],
                )
                .unwrap(),
            )
            .unwrap();

        assert!(AppManifestValidator::new().validate(&manifest).is_ok());
    }

    #[test]
    fn accepts_web_surface_entrypoints() {
        let mut manifest = manifest();
        manifest.add_surface(surface(Some("main"))).unwrap();

        assert!(AppManifestValidator::new().validate(&manifest).is_ok());
    }

    #[test]
    fn rejects_surface_for_missing_entrypoint() {
        let mut manifest = manifest();
        manifest.add_surface(surface(Some("overlay"))).unwrap();

        assert!(matches!(
            AppManifestValidator::new().validate(&manifest),
            Err(AppManifestValidationError::SurfaceEntrypointMissing(_, entrypoint))
                if entrypoint.as_str() == "overlay"
        ));
    }

    #[test]
    fn rejects_surface_entrypoint_that_is_not_a_web_asset() {
        let mut runtime = RuntimeDescriptor::container();
        runtime
            .add_entrypoint(RuntimeEntrypoint::container_artifact(
                RuntimeEntrypointId::parse("service").unwrap(),
                PackagePath::parse("runtime/server.oci").unwrap(),
            ))
            .unwrap();
        let mut container = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Notes",
            runtime,
        )
        .unwrap();
        container.add_surface(surface(Some("service"))).unwrap();

        assert!(matches!(
            AppManifestValidator::new().validate(&container),
            Err(AppManifestValidationError::SurfaceEntrypointIncompatible { .. })
        ));
    }

    #[test]
    fn rejects_oidc_callback_for_missing_entrypoint() {
        let mut manifest = manifest();
        manifest
            .declare_oidc_client(
                OidcClientDeclaration::new(
                    OidcClientType::Public,
                    RuntimeEntrypointId::parse("missing").unwrap(),
                    OidcCallbackPath::parse("/oidc/callback").unwrap(),
                    vec![OidcScope::OpenId],
                )
                .unwrap(),
            )
            .unwrap();

        assert!(matches!(
            AppManifestValidator::new().validate(&manifest),
            Err(AppManifestValidationError::OidcCallbackEntrypointMissing(_))
        ));
    }
}
