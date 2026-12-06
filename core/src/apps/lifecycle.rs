use std::error::Error;
use std::fmt;

use crate::{Identity, InMemoryGrantStore, InstallationId, PermissionGrant, PlatformState};

use super::{
    AppManifest, AppManifestValidator, InstalledApp, InstalledAppError, InstalledAppRegistryError,
    PlatformDeregistrationReport, PlatformRegistrar, PlatformRegistrarError, PlatformRegistration,
    PlatformRegistrationError,
};

#[derive(Debug, Default, Clone, Copy)]
pub struct AppLifecycle {
    validator: AppManifestValidator,
    registrar: PlatformRegistrar,
}

#[derive(Debug, Clone)]
pub struct AppUninstallResult {
    app: InstalledApp,
    deregistration: PlatformDeregistrationReport,
    revoked_grants: Vec<PermissionGrant>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppLifecycleError {
    InvalidApp(InstalledAppError),
    RegistrationPreparationFailed(PlatformRegistrationError),
    InstalledAppConflict(InstalledAppRegistryError),
    PlatformRegistrationConflict(PlatformRegistrarError),
    InstallationNotFound,
    UpdateIdentityMismatch,
    UpdateVersionNotNewer,
    UpdateRuntimeKindChanged,
    UpdateDatabasesChanged,
    UpdateOidcChanged,
}

impl AppLifecycle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn install(
        &self,
        manifest: AppManifest,
        state: &mut PlatformState,
    ) -> Result<InstalledApp, AppLifecycleError> {
        /*
         * Build the concrete installation.
         */

        let app = InstalledApp::create(manifest, &self.validator)
            .map_err(AppLifecycleError::InvalidApp)?;

        self.register(app, state)
    }

    /// Restores an already validated installation identity into staged state.
    ///
    /// This is used by snapshot and durable operation recovery. It performs
    /// the same conflict checks and atomic derived-registry registration as a
    /// new installation, but never generates a replacement installation ID.
    pub fn restore(
        &self,
        app: InstalledApp,
        state: &mut PlatformState,
    ) -> Result<InstalledApp, AppLifecycleError> {
        self.register(app, state)
    }

    fn register(
        &self,
        app: InstalledApp,
        state: &mut PlatformState,
    ) -> Result<InstalledApp, AppLifecycleError> {
        /*
         * Build the complete platform
         * registration before mutating state.
         */

        let registration = PlatformRegistration::prepare(&app)
            .map_err(AppLifecycleError::RegistrationPreparationFailed)?;

        /*
         * Complete preflight.
         */

        state
            .installed_apps()
            .can_register(&app)
            .map_err(AppLifecycleError::InstalledAppConflict)?;

        self.registrar
            .can_register(&registration, state)
            .map_err(AppLifecycleError::PlatformRegistrationConflict)?;

        /*
         * Everything after this point happens
         * against a staged copy.
         */

        let mut staged = state.clone();

        staged
            .installed_apps_mut()
            .register(app.clone())
            .map_err(AppLifecycleError::InstalledAppConflict)?;

        self.registrar
            .apply_registration(&registration, &mut staged)
            .map_err(AppLifecycleError::PlatformRegistrationConflict)?;

        /*
         * Atomic commit.
         */

        *state = staged;

        Ok(app)
    }

    /// Replaces one installed app with a newer manifest while preserving its
    /// installation identity, grants and private data.
    pub fn update(
        &self,
        manifest: AppManifest,
        installation_id: &InstallationId,
        state: &mut PlatformState,
    ) -> Result<InstalledApp, AppLifecycleError> {
        let previous = state
            .installed_apps()
            .get_by_installation_id(installation_id)
            .cloned()
            .ok_or(AppLifecycleError::InstallationNotFound)?;

        if manifest.app_id() != previous.identity().app_id()
            || manifest.publisher_id() != previous.identity().publisher_id()
        {
            return Err(AppLifecycleError::UpdateIdentityMismatch);
        }

        if manifest.version() <= previous.manifest().version() {
            return Err(AppLifecycleError::UpdateVersionNotNewer);
        }

        if manifest.runtime().kind() != previous.manifest().runtime().kind() {
            return Err(AppLifecycleError::UpdateRuntimeKindChanged);
        }

        if manifest.databases() != previous.manifest().databases() {
            return Err(AppLifecycleError::UpdateDatabasesChanged);
        }

        if manifest.oidc_client() != previous.manifest().oidc_client() {
            return Err(AppLifecycleError::UpdateOidcChanged);
        }

        let app = InstalledApp::restore(previous.identity().clone(), manifest, &self.validator)
            .map_err(AppLifecycleError::InvalidApp)?;
        let registration = PlatformRegistration::prepare(&app)
            .map_err(AppLifecycleError::RegistrationPreparationFailed)?;

        let mut staged = state.clone();
        self.registrar.apply_deregistration(&previous, &mut staged);
        staged
            .installed_apps_mut()
            .remove(installation_id)
            .ok_or(AppLifecycleError::InstallationNotFound)?;

        staged
            .installed_apps()
            .can_register(&app)
            .map_err(AppLifecycleError::InstalledAppConflict)?;
        self.registrar
            .can_register(&registration, &staged)
            .map_err(AppLifecycleError::PlatformRegistrationConflict)?;

        staged
            .installed_apps_mut()
            .register(app.clone())
            .map_err(AppLifecycleError::InstalledAppConflict)?;
        self.registrar
            .apply_registration(&registration, &mut staged)
            .map_err(AppLifecycleError::PlatformRegistrationConflict)?;

        *state = staged;
        Ok(app)
    }

    pub fn uninstall(
        &self,
        installation_id: &InstallationId,
        state: &mut PlatformState,
        grant_store: &mut InMemoryGrantStore,
    ) -> Result<AppUninstallResult, AppLifecycleError> {
        /*
         * Resolve and clone before taking mutable
         * access to PlatformState.
         */

        let app = state
            .installed_apps()
            .get_by_installation_id(installation_id)
            .cloned()
            .ok_or(AppLifecycleError::InstallationNotFound)?;

        let mut staged = state.clone();
        let mut staged_grants = grant_store.clone();

        let deregistration = self.registrar.apply_deregistration(&app, &mut staged);

        let removed = staged
            .installed_apps_mut()
            .remove(installation_id)
            .ok_or(AppLifecycleError::InstallationNotFound)?;

        let subject = Identity::App(removed.identity().clone());
        let revoked_grants = staged_grants.remove_for_subject(&subject);

        /*
         * Only now replace the live state.
         */

        *state = staged;
        *grant_store = staged_grants;

        Ok(AppUninstallResult {
            app: removed,
            deregistration,
            revoked_grants,
        })
    }
}

impl AppUninstallResult {
    pub fn app(&self) -> &InstalledApp {
        &self.app
    }

    pub fn deregistration(&self) -> &PlatformDeregistrationReport {
        &self.deregistration
    }

    pub fn revoked_grants(&self) -> &[PermissionGrant] {
        &self.revoked_grants
    }
}

impl fmt::Display for AppLifecycleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidApp(error) => {
                write!(f, "cannot install app: {error}")
            }

            Self::RegistrationPreparationFailed(error) => {
                write!(f, "cannot prepare app registration: {error}")
            }

            Self::InstalledAppConflict(error) => {
                write!(f, "installed app conflict: {error}")
            }

            Self::PlatformRegistrationConflict(error) => {
                write!(f, "platform registration conflict: {error}")
            }

            Self::InstallationNotFound => {
                write!(f, "app installation was not found")
            }
            Self::UpdateIdentityMismatch => {
                write!(f, "app update changes the app or publisher identity")
            }
            Self::UpdateVersionNotNewer => {
                write!(
                    f,
                    "app update version must be newer than the installed version"
                )
            }
            Self::UpdateRuntimeKindChanged => {
                write!(f, "app update cannot change the runtime kind")
            }
            Self::UpdateDatabasesChanged => {
                write!(f, "app update cannot change database declarations")
            }
            Self::UpdateOidcChanged => {
                write!(f, "app update cannot change the OIDC client declaration")
            }
        }
    }
}

impl Error for AppLifecycleError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::InvalidApp(error) => Some(error),

            Self::RegistrationPreparationFailed(error) => Some(error),

            Self::InstalledAppConflict(error) => Some(error),

            Self::PlatformRegistrationConflict(error) => Some(error),

            Self::InstallationNotFound
            | Self::UpdateIdentityMismatch
            | Self::UpdateVersionNotNewer
            | Self::UpdateRuntimeKindChanged
            | Self::UpdateDatabasesChanged
            | Self::UpdateOidcChanged => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::{
        AppDatabaseDeclaration, AppDatabaseId, AppId, AppVersion, CapabilityId, CommandAction,
        CommandContributionDeclaration, Contribution, ContributionId, ContributionKind, EventName,
        PermissionId, PermissionScope, PublisherId, SearchContributionDeclaration, UserId,
        UserIdentity,
    };

    fn web_runtime() -> crate::RuntimeDescriptor {
        let mut runtime = crate::RuntimeDescriptor::web();

        runtime
            .add_entrypoint(crate::RuntimeEntrypoint::web_asset(
                crate::RuntimeEntrypointId::parse("main").unwrap(),
                crate::PackagePath::parse("frontend/index.html").unwrap(),
            ))
            .unwrap();

        runtime
    }

    fn manifest() -> AppManifest {
        manifest_at(AppVersion::new(1, 0, 0))
    }

    fn manifest_at(version: AppVersion) -> AppManifest {
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            version,
            "Notes",
            web_runtime(),
        )
        .unwrap();

        manifest
            .add_provided_capability(CapabilityId::parse("rumahl.search.query").unwrap())
            .unwrap();

        manifest
            .add_contribution(
                CommandContributionDeclaration::new(
                    ContributionId::parse("com.rumahl.notes.open").unwrap(),
                    "Open Notes",
                    CommandAction::open_app(AppId::parse("com.rumahl.notes").unwrap()),
                )
                .unwrap()
                .into(),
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

        manifest
            .add_event_subscription(EventName::parse("rumahl.files.changed").unwrap())
            .unwrap();

        manifest
            .add_database(AppDatabaseDeclaration::new(
                AppDatabaseId::parse("primary").unwrap(),
            ))
            .unwrap();

        manifest
    }

    #[test]
    fn installs_app_and_platform_registration() {
        let lifecycle = AppLifecycle::new();

        let mut state = PlatformState::new();

        let app = lifecycle.install(manifest(), &mut state).unwrap();

        assert_eq!(state.installed_apps().len(), 1);

        assert_eq!(state.capability_registry().len(), 1);

        assert_eq!(state.contribution_registry().len(), 2);

        assert_eq!(state.command_registry().len(), 1);

        assert_eq!(state.search_registry().len(), 1);

        assert_eq!(state.event_bus().len(), 1);

        assert_eq!(state.database_registry().len(), 1);

        assert!(
            state
                .installed_apps()
                .get_by_installation_id(app.installation_id())
                .is_some()
        );
    }

    #[test]
    fn updates_app_in_place_and_keeps_installation_identity() {
        let lifecycle = AppLifecycle::new();
        let mut state = PlatformState::new();
        let installed = lifecycle.install(manifest(), &mut state).unwrap();
        let installation_id = *installed.installation_id();

        let updated = lifecycle
            .update(
                manifest_at(AppVersion::new(1, 1, 0)),
                &installation_id,
                &mut state,
            )
            .unwrap();

        assert_eq!(updated.installation_id(), &installation_id);
        assert_eq!(updated.manifest().version(), &AppVersion::new(1, 1, 0));
        assert_eq!(state.installed_apps().len(), 1);
        assert_eq!(
            state
                .installed_apps()
                .get_by_installation_id(&installation_id)
                .unwrap()
                .manifest()
                .version(),
            &AppVersion::new(1, 1, 0)
        );
        assert_eq!(state.capability_registry().len(), 1);
        assert_eq!(state.contribution_registry().len(), 2);
        assert_eq!(state.database_registry().len(), 1);
    }

    #[test]
    fn rejects_update_without_a_newer_version() {
        let lifecycle = AppLifecycle::new();
        let mut state = PlatformState::new();
        let installed = lifecycle.install(manifest(), &mut state).unwrap();
        let installation_id = *installed.installation_id();

        assert_eq!(
            lifecycle
                .update(manifest(), &installation_id, &mut state)
                .unwrap_err(),
            AppLifecycleError::UpdateVersionNotNewer
        );
        assert_eq!(
            lifecycle
                .update(
                    manifest_at(AppVersion::new(0, 9, 0)),
                    &installation_id,
                    &mut state,
                )
                .unwrap_err(),
            AppLifecycleError::UpdateVersionNotNewer
        );
        assert_eq!(state.installed_apps().len(), 1);
    }

    #[test]
    fn rejects_update_with_changed_publisher() {
        let lifecycle = AppLifecycle::new();
        let mut state = PlatformState::new();
        let installed = lifecycle.install(manifest(), &mut state).unwrap();
        let installation_id = *installed.installation_id();
        let mut next = manifest_at(AppVersion::new(1, 1, 0));
        next = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.example").unwrap(),
            AppVersion::new(1, 1, 0),
            next.display_name(),
            web_runtime(),
        )
        .unwrap();

        assert_eq!(
            lifecycle
                .update(next, &installation_id, &mut state)
                .unwrap_err(),
            AppLifecycleError::UpdateIdentityMismatch
        );
    }

    #[test]
    fn rejects_update_with_changed_database_declarations() {
        let lifecycle = AppLifecycle::new();
        let mut state = PlatformState::new();
        let installed = lifecycle.install(manifest(), &mut state).unwrap();
        let installation_id = *installed.installation_id();
        let mut next = manifest_at(AppVersion::new(1, 1, 0));
        next.add_database(AppDatabaseDeclaration::new(
            AppDatabaseId::parse("secondary").unwrap(),
        ))
        .unwrap();

        assert_eq!(
            lifecycle
                .update(next, &installation_id, &mut state)
                .unwrap_err(),
            AppLifecycleError::UpdateDatabasesChanged
        );
        assert_eq!(state.installed_apps().len(), 1);
    }

    #[test]
    fn rejects_second_installation_of_same_app_without_mutating_state() {
        let lifecycle = AppLifecycle::new();

        let mut state = PlatformState::new();

        lifecycle.install(manifest(), &mut state).unwrap();

        let installed_before = state.installed_apps().len();

        let capabilities_before = state.capability_registry().len();

        let contributions_before = state.contribution_registry().len();

        let commands_before = state.command_registry().len();

        let searches_before = state.search_registry().len();

        let subscriptions_before = state.event_bus().len();

        let databases_before = state.database_registry().len();

        let result = lifecycle.install(manifest(), &mut state);

        assert_eq!(
            result.unwrap_err(),
            AppLifecycleError::InstalledAppConflict(InstalledAppRegistryError::AppAlreadyInstalled)
        );

        assert_eq!(state.installed_apps().len(), installed_before);

        assert_eq!(state.capability_registry().len(), capabilities_before);

        assert_eq!(state.contribution_registry().len(), contributions_before);

        assert_eq!(state.command_registry().len(), commands_before);

        assert_eq!(state.search_registry().len(), searches_before);

        assert_eq!(state.event_bus().len(), subscriptions_before);

        assert_eq!(state.database_registry().len(), databases_before);
    }

    #[test]
    fn platform_conflict_does_not_register_installed_app() {
        let lifecycle = AppLifecycle::new();

        let mut state = PlatformState::new();

        let other_app = InstalledApp::create(
            AppManifest::new(
                AppId::parse("com.rumahl.other").unwrap(),
                PublisherId::parse("com.rumahl").unwrap(),
                AppVersion::new(1, 0, 0),
                "Other",
                web_runtime(),
            )
            .unwrap(),
            &AppManifestValidator::new(),
        )
        .unwrap();

        state
            .contribution_registry_mut()
            .register(
                Contribution::new(
                    ContributionId::parse("com.rumahl.notes.open").unwrap(),
                    other_app.identity().clone().into(),
                    ContributionKind::parse("command").unwrap(),
                )
                .unwrap(),
            )
            .unwrap();

        let result = lifecycle.install(manifest(), &mut state);

        assert!(matches!(
            result,
            Err(AppLifecycleError::PlatformRegistrationConflict(
                PlatformRegistrarError::ContributionConflict(_)
            ))
        ));

        assert!(state.installed_apps().is_empty());

        /*
         * Only the contribution that existed
         * before the attempted installation
         * remains.
         */

        assert_eq!(state.contribution_registry().len(), 1);

        assert!(state.capability_registry().is_empty());

        assert!(state.command_registry().is_empty());

        assert!(state.search_registry().is_empty());

        assert!(state.event_bus().is_empty());
        assert!(state.database_registry().is_empty());
    }

    #[test]
    fn uninstalls_app_and_all_platform_registration() {
        let lifecycle = AppLifecycle::new();

        let mut state = PlatformState::new();

        let app = lifecycle.install(manifest(), &mut state).unwrap();

        let installation_id = *app.installation_id();
        let grant = PermissionGrant::new(
            app.identity().clone().into(),
            PermissionId::parse("rumahl.files.read").unwrap(),
            PermissionScope::AppPrivate,
            Vec::new(),
            UserIdentity::new(UserId::new()).into(),
        )
        .unwrap();
        let mut grants = InMemoryGrantStore::new();
        grants.insert(grant);

        let result = lifecycle
            .uninstall(&installation_id, &mut state, &mut grants)
            .unwrap();

        assert_eq!(result.app().installation_id(), &installation_id);

        assert!(!result.deregistration().is_empty());
        assert_eq!(result.revoked_grants().len(), 1);

        assert!(state.installed_apps().is_empty());

        assert!(state.capability_registry().is_empty());

        assert!(state.contribution_registry().is_empty());

        assert!(state.command_registry().is_empty());

        assert!(state.search_registry().is_empty());

        assert!(state.event_bus().is_empty());
        assert!(state.database_registry().is_empty());
        assert!(grants.is_empty());
    }

    #[test]
    fn rejects_uninstall_of_unknown_installation() {
        let lifecycle = AppLifecycle::new();

        let mut state = PlatformState::new();

        let installation_id = InstallationId::new();
        let mut grants = InMemoryGrantStore::new();

        let result = lifecycle.uninstall(&installation_id, &mut state, &mut grants);

        assert!(matches!(
            result,
            Err(AppLifecycleError::InstallationNotFound)
        ));

        assert!(state.installed_apps().is_empty());
        assert!(grants.is_empty());
    }
}
