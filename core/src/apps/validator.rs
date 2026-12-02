use std::error::Error;
use std::fmt;

use crate::{
    CapabilityId, ContainerNetwork, ContributionId, NetworkEgress, OidcClientType,
    OsPermissionCatalogError, PermissionScope, RuntimeEntrypointId, RuntimeEntrypointKind,
    RuntimeKind, os_permission_catalog_validate,
};

use super::{AppManifest, ContributionDeclaration, RuntimeLifecycle};

#[derive(Debug, Default, Clone, Copy)]
pub struct AppManifestValidator;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppManifestValidationError {
    MissingRuntimeEntrypoint {
        runtime: RuntimeKind,
        required: RuntimeEntrypointKind,
    },
    /// Native apps have no OIDC callback surface in the current contract.
    NativeOidcUnsupported,
    /// Native apps have no database delivery contract.
    NativeDatabaseUnsupported,
    MultipleNativeArtifacts,
    MultipleContainerArtifacts,
    MultipleContainerEndpoints,
    AlwaysOnRequiresContainerRuntime(RuntimeKind),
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
    /// A scoped network permission needs a bridge container network so the
    /// host firewall can enforce it. A host-network service bypasses that
    /// boundary, so the combination is rejected.
    NetworkScopeRequiresBridgeRuntime,
    /// Native apps share the host network and have no enforcing boundary, so
    /// they cannot request a scoped network permission.
    NetworkScopeUnsupportedForRuntime(RuntimeKind),
    InvalidRuntime(crate::RuntimeDescriptorError),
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
        if manifest.runtime().kind() == RuntimeKind::Native && !manifest.databases().is_empty() {
            return Err(AppManifestValidationError::NativeDatabaseUnsupported);
        }
        self.validate_lifecycle(manifest)?;
        self.validate_connectors(manifest)?;
        self.validate_stream_presentation(manifest)?;
        self.validate_oidc(manifest)?;
        self.validate_surfaces(manifest)?;
        self.validate_permission_requests(manifest)?;
        self.validate_network_scope(manifest)?;

        for contribution in manifest.contributions() {
            self.validate_contribution(manifest, contribution)?;
        }

        Ok(())
    }

    /// A scoped network reach is only meaningful where the platform can
    /// enforce it: brokered web apps and bridge containers.
    fn validate_network_scope(
        &self,
        manifest: &AppManifest,
    ) -> Result<(), AppManifestValidationError> {
        let egress = manifest.network_egress();
        if !matches!(egress, NetworkEgress::Internet | NetworkEgress::Local) {
            return Ok(());
        }
        match manifest.runtime().kind() {
            RuntimeKind::Web => Ok(()),
            RuntimeKind::Container => {
                if manifest
                    .runtime()
                    .services()
                    .iter()
                    .any(|service| service.network() == ContainerNetwork::Host)
                {
                    return Err(AppManifestValidationError::NetworkScopeRequiresBridgeRuntime);
                }
                Ok(())
            }
            RuntimeKind::Native => Err(
                AppManifestValidationError::NetworkScopeUnsupportedForRuntime(RuntimeKind::Native),
            ),
        }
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
            && manifest.runtime().kind() != RuntimeKind::Container
        {
            return Err(
                AppManifestValidationError::AlwaysOnRequiresContainerRuntime(
                    manifest.runtime().kind(),
                ),
            );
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
        if runtime.kind() != RuntimeKind::Container {
            return Err(AppManifestValidationError::StreamRequiresContainerRuntime(
                runtime.kind(),
            ));
        }
        let entrypoint = runtime.entrypoint(stream.app_entrypoint()).ok_or_else(|| {
            AppManifestValidationError::StreamEntrypointMissing(stream.app_entrypoint().clone())
        })?;
        if entrypoint.kind() != RuntimeEntrypointKind::ContainerArtifact {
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
            RuntimeKind::Native => {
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
            RuntimeKind::Native => {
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

        let required = match runtime.kind() {
            RuntimeKind::Web => RuntimeEntrypointKind::WebAsset,
            RuntimeKind::Container => RuntimeEntrypointKind::ContainerArtifact,
            RuntimeKind::Native => RuntimeEntrypointKind::NativeArtifact,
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

        // The legacy artifact path supports one image per installation. A
        // registry service stack declares its images under `runtime.services`
        // instead and may have several.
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

        // One executable per installation: staging, fingerprinting and the
        // sandbox launch all bind to the single signed artifact.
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

        // One launchable web surface per app; additional endpoints may exist
        // as OIDC-only declarations but only one can own the app host.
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

            Self::AlwaysOnRequiresContainerRuntime(runtime) => write!(
                f,
                "an always-on lifecycle requires a container runtime, found '{runtime:?}'"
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
            Self::NetworkScopeRequiresBridgeRuntime => write!(
                f,
                "a scoped network permission requires a bridge container network; host-network services cannot be scoped"
            ),
            Self::NetworkScopeUnsupportedForRuntime(runtime) => write!(
                f,
                "runtime '{runtime:?}' cannot enforce a scoped network permission"
            ),
            Self::InvalidRuntime(error) => {
                write!(f, "runtime descriptor is invalid: {error}")
            }
        }
    }
}

impl Error for AppManifestValidationError {}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::{
        AppId, AppVersion, CapabilityId, CommandAction, CommandContributionDeclaration,
        ConnectorDeclaration, ConnectorTarget, ContainerHttpEndpoint, ContributionId,
        NativeArtifact, OidcCallbackPath, OidcClientDeclaration, OidcScope, PackagePath,
        PermissionId, PermissionRequest, PermissionScope, PublisherId, RuntimeDescriptor,
        RuntimeEndpointId, RuntimeEntrypoint, RuntimeEntrypointId, SearchContributionDeclaration,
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
    fn network_scope_requires_an_honored_permission_scope() {
        let mut manifest = manifest();
        manifest
            .add_permission_request(PermissionRequest::new(
                PermissionId::parse("com.rumahl.os.network").unwrap(),
                PermissionScope::AppPrivate,
                false,
                None,
            ))
            .unwrap();
        // A permission in a scope the platform does not honor cannot grant
        // network reach.
        assert_eq!(manifest.network_egress(), crate::NetworkEgress::None);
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
            Err(AppManifestValidationError::AlwaysOnRequiresContainerRuntime(RuntimeKind::Web))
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

    fn container_manifest_with_http_endpoint() -> AppManifest {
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
                ContainerHttpEndpoint::http(8080, "/", Some("/healthz")).unwrap(),
            ))
            .unwrap();
        AppManifest::new(
            AppId::parse("org.jellyfin.server").unwrap(),
            PublisherId::parse("org.jellyfin").unwrap(),
            AppVersion::new(1, 0, 0),
            "Jellyfin",
            runtime,
        )
        .unwrap()
    }

    #[test]
    fn accepts_a_single_container_http_endpoint() {
        let manifest = container_manifest_with_http_endpoint();

        assert!(AppManifestValidator::new().validate(&manifest).is_ok());
        let (id, http) = manifest.runtime().container_http_endpoint().unwrap();
        assert_eq!(id.as_str(), "main");
        assert_eq!(http.port(), 8080);
    }

    #[test]
    fn rejects_a_second_container_artifact() {
        let mut manifest = container_manifest_with_http_endpoint();
        let mut runtime = manifest.runtime().clone();
        runtime
            .add_entrypoint(RuntimeEntrypoint::container_artifact(
                RuntimeEntrypointId::parse("helper").unwrap(),
                PackagePath::parse("runtime/helper.oci").unwrap(),
            ))
            .unwrap();
        manifest = AppManifest::new(
            AppId::parse("org.jellyfin.server").unwrap(),
            PublisherId::parse("org.jellyfin").unwrap(),
            AppVersion::new(1, 0, 0),
            "Jellyfin",
            runtime,
        )
        .unwrap();

        assert_eq!(
            AppManifestValidator::new().validate(&manifest).unwrap_err(),
            AppManifestValidationError::MultipleContainerArtifacts
        );
    }

    #[test]
    fn rejects_a_second_container_http_endpoint() {
        let mut manifest = container_manifest_with_http_endpoint();
        let mut runtime = manifest.runtime().clone();
        runtime
            .add_entrypoint(RuntimeEntrypoint::container_endpoint(
                RuntimeEntrypointId::parse("admin").unwrap(),
                RuntimeEndpointId::parse("admin").unwrap(),
                ContainerHttpEndpoint::http(9090, "/", None).unwrap(),
            ))
            .unwrap();
        manifest = AppManifest::new(
            AppId::parse("org.jellyfin.server").unwrap(),
            PublisherId::parse("org.jellyfin").unwrap(),
            AppVersion::new(1, 0, 0),
            "Jellyfin",
            runtime,
        )
        .unwrap();

        assert_eq!(
            AppManifestValidator::new().validate(&manifest).unwrap_err(),
            AppManifestValidationError::MultipleContainerEndpoints
        );
    }

    #[test]
    fn legacy_endpoint_without_http_metadata_stays_installable() {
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
            AppId::parse("org.jellyfin.server").unwrap(),
            PublisherId::parse("org.jellyfin").unwrap(),
            AppVersion::new(1, 0, 0),
            "Jellyfin",
            runtime,
        )
        .unwrap();

        assert!(AppManifestValidator::new().validate(&manifest).is_ok());
        assert!(manifest.runtime().container_http_endpoint().is_none());
    }

    #[test]
    fn accepts_a_native_artifact_entrypoint() {
        let mut runtime = RuntimeDescriptor::native();
        runtime
            .add_entrypoint(RuntimeEntrypoint::native_artifact(
                RuntimeEntrypointId::parse("main").unwrap(),
                NativeArtifact::new(
                    PackagePath::parse("runtime/helper").unwrap(),
                    "x86_64-unknown-linux-gnu",
                )
                .unwrap(),
            ))
            .unwrap();
        let manifest = AppManifest::new(
            AppId::parse("com.rumahl.native-helper").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Native Helper",
            runtime,
        )
        .unwrap();

        assert!(AppManifestValidator::new().validate(&manifest).is_ok());
    }

    #[test]
    fn rejects_a_native_runtime_without_an_artifact() {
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
            AppManifestValidationError::MissingRuntimeEntrypoint {
                runtime: RuntimeKind::Native,
                required: RuntimeEntrypointKind::NativeArtifact,
            }
        );
    }

    #[test]
    fn rejects_native_database_delivery() {
        let mut runtime = RuntimeDescriptor::native();
        runtime
            .add_entrypoint(RuntimeEntrypoint::native_artifact(
                RuntimeEntrypointId::parse("main").unwrap(),
                NativeArtifact::new(
                    PackagePath::parse("runtime/helper").unwrap(),
                    "x86_64-unknown-linux-gnu",
                )
                .unwrap(),
            ))
            .unwrap();
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.native-helper").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Native Helper",
            runtime,
        )
        .unwrap();
        manifest
            .add_database(crate::AppDatabaseDeclaration::new(
                crate::AppDatabaseId::parse("primary").unwrap(),
            ))
            .unwrap();

        assert_eq!(
            AppManifestValidator::new().validate(&manifest).unwrap_err(),
            AppManifestValidationError::NativeDatabaseUnsupported
        );
    }

    #[test]
    fn rejects_multiple_native_artifacts() {
        let mut runtime = RuntimeDescriptor::native();
        for id in ["main", "second"] {
            runtime
                .add_entrypoint(RuntimeEntrypoint::native_artifact(
                    RuntimeEntrypointId::parse(id).unwrap(),
                    NativeArtifact::new(
                        PackagePath::parse(format!("runtime/{id}")).unwrap(),
                        "x86_64-unknown-linux-gnu",
                    )
                    .unwrap(),
                ))
                .unwrap();
        }
        let manifest = AppManifest::new(
            AppId::parse("com.rumahl.native-helper").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Native Helper",
            runtime,
        )
        .unwrap();

        assert_eq!(
            AppManifestValidator::new().validate(&manifest).unwrap_err(),
            AppManifestValidationError::MultipleNativeArtifacts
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
