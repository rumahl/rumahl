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

#[derive(Debug, Clone)]
pub struct AppUpdateResult {
    app: InstalledApp,
    previous: InstalledApp,
    deregistration: PlatformDeregistrationReport,
}

impl AppUpdateResult {
    pub fn app(&self) -> &InstalledApp {
        &self.app
    }

    pub fn previous(&self) -> &InstalledApp {
        &self.previous
    }

    pub fn deregistration(&self) -> &PlatformDeregistrationReport {
        &self.deregistration
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppLifecycleError {
    InvalidApp(InstalledAppError),
    RegistrationPreparationFailed(PlatformRegistrationError),
    InstalledAppConflict(InstalledAppRegistryError),
    PlatformRegistrationConflict(PlatformRegistrarError),
    InstallationNotFound,
    /// An update must move forward; reinstalling the same version is not one.
    VersionNotNewer,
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

    /// Replaces the manifest of an existing installation with another version.
    ///
    /// The installation keeps its identity, so grants, databases, OIDC
    /// registration and the private data directory survive an update. Only the
    /// derived platform registration is rebuilt from the new manifest, and it
    /// happens atomically: a conflict leaves the previous installation intact.
    ///
    /// Explicit package imports may move backwards as well as forwards. The
    /// store's automatic update scheduler still only proposes newer versions;
    /// choosing an archived release is a user action, and the signed manifest
    /// plus the install preview are the consent surface for that action.
    pub fn update(
        &self,
        installation_id: &InstallationId,
        manifest: AppManifest,
        state: &mut PlatformState,
    ) -> Result<AppUpdateResult, AppLifecycleError> {
        let previous = state
            .installed_apps()
            .get_by_installation_id(installation_id)
            .cloned()
            .ok_or(AppLifecycleError::InstallationNotFound)?;
        let app = InstalledApp::restore(previous.identity().clone(), manifest, &self.validator)
            .map_err(AppLifecycleError::InvalidApp)?;
        let registration = PlatformRegistration::prepare(&app)
            .map_err(AppLifecycleError::RegistrationPreparationFailed)?;

        let mut staged = state.clone();
        let deregistration = self.registrar.apply_deregistration(&previous, &mut staged);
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
        Ok(AppUpdateResult {
            app,
            previous,
            deregistration,
        })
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

            Self::VersionNotNewer => {
                write!(
                    f,
                    "an app update must install a newer version than the current one"
                )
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

            Self::VersionNotNewer => None,

            Self::InstallationNotFound => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::{
        AppDatabaseDeclaration, AppDatabaseId, AppId, AppVersion, CapabilityId, CommandAction,
        CommandContributionDeclaration, Contribution, ContributionId, ContributionKind, EventName,
        PermissionId, PermissionScope, PublisherId, ResourceKey, ResourceKind, ResourceNamespace,
        ResourceRef, SearchContributionDeclaration, UserId, UserIdentity,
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
        let mut manifest = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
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
    fn updates_to_a_newer_version_keeping_identity_grants_and_data() {
        let lifecycle = AppLifecycle::new();
        let mut state = PlatformState::new();
        let app = lifecycle.install(manifest(), &mut state).unwrap();
        let installation_id = *app.installation_id();
        let mut grants = InMemoryGrantStore::new();
        grants.insert(
            PermissionGrant::new(
                app.identity().clone().into(),
                PermissionId::parse("rumahl.files.read").unwrap(),
                PermissionScope::Explicit,
                vec![ResourceRef::new(
                    ResourceNamespace::parse("rumahl.files").unwrap(),
                    ResourceKind::parse("file").unwrap(),
                    ResourceKey::parse("document-1").unwrap(),
                )],
                UserIdentity::new(UserId::new()).into(),
            )
            .unwrap(),
        );

        let mut next = manifest();
        next.set_version(AppVersion::new(1, 1, 0));
        next.add_contribution(
            CommandContributionDeclaration::new(
                ContributionId::parse("com.rumahl.notes.export").unwrap(),
                "Export Notes",
                CommandAction::open_app(AppId::parse("com.rumahl.notes").unwrap()),
            )
            .unwrap()
            .into(),
        )
        .unwrap();

        let result = lifecycle
            .update(&installation_id, next, &mut state)
            .unwrap();

        assert_eq!(result.app().installation_id(), &installation_id);
        assert_eq!(
            *result.previous().manifest().version(),
            AppVersion::new(1, 0, 0)
        );
        assert_eq!(state.installed_apps().len(), 1);
        assert_eq!(
            *state.installed_apps().apps()[0].manifest().version(),
            AppVersion::new(1, 1, 0)
        );
        // The new command is registered, the old ones survive, data bindings
        // and grants are untouched.
        assert_eq!(state.command_registry().len(), 2);
        assert_eq!(state.contribution_registry().len(), 3);
        assert_eq!(state.database_registry().len(), 1);
        assert_eq!(grants.len(), 1);
        assert_eq!(state.installed_apps().apps()[0].identity(), app.identity());
    }

    #[test]
    fn updates_accept_same_and_older_versions_but_not_another_publisher() {
        let lifecycle = AppLifecycle::new();
        let mut state = PlatformState::new();
        let app = lifecycle.install(manifest(), &mut state).unwrap();
        let installation_id = *app.installation_id();

        // Re-selecting the current version is a valid explicit install.
        let same = lifecycle
            .update(&installation_id, manifest(), &mut state)
            .unwrap();
        assert_eq!(same.app().installation_id(), &installation_id);
        assert_eq!(
            *state.installed_apps().apps()[0].manifest().version(),
            AppVersion::new(1, 0, 0)
        );

        // Selecting an archived release moves the installation backwards while
        // keeping its identity and data bindings.
        let mut older = manifest();
        older.set_version(AppVersion::new(0, 9, 0));
        let downgrade = lifecycle
            .update(&installation_id, older, &mut state)
            .unwrap();
        assert_eq!(downgrade.app().installation_id(), &installation_id);
        assert_eq!(
            *downgrade.previous().manifest().version(),
            AppVersion::new(1, 0, 0)
        );
        assert_eq!(
            *state.installed_apps().apps()[0].manifest().version(),
            AppVersion::new(0, 9, 0)
        );

        // Different publisher.
        let mut foreign = AppManifest::new(
            AppId::parse("com.rumahl.notes").unwrap(),
            PublisherId::parse("com.example").unwrap(),
            AppVersion::new(2, 0, 0),
            "Notes",
            web_runtime(),
        )
        .unwrap();
        foreign.set_version(AppVersion::new(2, 0, 0));
        assert!(matches!(
            lifecycle.update(&installation_id, foreign, &mut state),
            Err(AppLifecycleError::InvalidApp(
                InstalledAppError::PublisherIdMismatch
            ))
        ));
        // Unknown installation.
        assert_eq!(
            lifecycle
                .update(&InstallationId::new(), manifest(), &mut state)
                .unwrap_err(),
            AppLifecycleError::InstallationNotFound
        );
        // Nothing changed on the failed attempts.
        assert_eq!(state.installed_apps().len(), 1);
        assert_eq!(
            *state.installed_apps().apps()[0].manifest().version(),
            AppVersion::new(0, 9, 0)
        );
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
