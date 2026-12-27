use std::error::Error;
use std::fmt;

use rumahl_core::{
    AppDatabaseProvider, AppLifecycle, AppLifecycleError, AppManifest, AppOperation,
    AppOperationError, AppOperationId, AppOperationKind, AppOperationPhase, AppOperationRepository,
    AppOperationResource, AppOperationResourceState, AppRuntimeProvider, Identity,
    InMemoryGrantStore, InstallationId, InstalledApp, PlatformSnapshot, PlatformSnapshotRepository,
    PlatformState, RuntimeProgressReporter, SecretStore, UnixTimestamp, UnixTimestampError,
};
use rumahl_oidc_provider::{
    InstalledAppOriginResolver, OidcClientProvisioningError, OidcClientRegistrar,
    OidcClientRepository,
};

use crate::RuntimeSecretDelivery;

type BoxedError = Box<dyn Error + Send + Sync + 'static>;

#[derive(Debug, Clone)]
pub struct AppInstallResult {
    operation_id: AppOperationId,
    app: InstalledApp,
}

#[derive(Debug, Clone)]
pub struct AppUninstallResult {
    operation_id: AppOperationId,
    app: InstalledApp,
}

#[derive(Debug, Clone)]
pub struct AppUpdateOutcome {
    operation_id: AppOperationId,
    app: InstalledApp,
}

impl AppUpdateOutcome {
    pub fn operation_id(&self) -> &AppOperationId {
        &self.operation_id
    }

    pub fn app(&self) -> &InstalledApp {
        &self.app
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppOperationRecoveryReport {
    resumed: usize,
    committed: usize,
    compensated: usize,
}

pub struct AppRuntimeServices<U, T> {
    provider: U,
    secrets: T,
}

#[derive(Debug)]
pub enum AppOperationRunnerError {
    Clock(UnixTimestampError),
    AppLifecycle(AppLifecycleError),
    Operation(AppOperationError),
    Journal(BoxedError),
    DatabaseProvider(BoxedError),
    RuntimeProvider(BoxedError),
    OidcProvisioning(BoxedError),
    SnapshotRepository(BoxedError),
    RuntimeSecretDelivery(BoxedError),
    OperationNotFound(AppOperationId),
    MissingOperationTarget(AppOperationId),
    UnsupportedOperationPlan(AppOperationId),
    UnsupportedOperationKind(AppOperationKind),
    UnsupportedOperationPhase(AppOperationPhase),
    UnexpectedResourceState {
        resource: AppOperationResource,
        state: AppOperationResourceState,
    },
    RecoveredTargetMismatch(AppOperationId),
}

/// Observer invoked before each resource step of an app operation, so the
/// platform can expose the real stage instead of guessing from timers.
pub type AppOperationObserver = std::sync::Arc<dyn Fn(AppOperationResource) + Send + Sync>;

/// Progress callback invoked while one resource step is executing. The
/// percentage is local to that resource (0..100) and the detail is a bounded
/// status string from the runtime provider.
pub type AppOperationProgressObserver =
    std::sync::Arc<dyn Fn(AppOperationResource, u8, &str) + Send + Sync>;

/// Executes and resumes durable app install and uninstall plans.
///
/// Every participant call is bracketed by journal transitions. A participant
/// left in `applying` is replayed after restart, so providers and runtime
/// delivery must honor their idempotency contracts. The platform snapshot is
/// the final resource and live in-memory state is published only after the
/// operation has been durably committed.
pub struct AppOperationRunner<J, D, U, R, O, P, S, T> {
    journal: J,
    database_provider: D,
    runtime_provider: U,
    oidc_registrar: OidcClientRegistrar<R, O>,
    snapshot_repository: P,
    secret_store: S,
    runtime_secrets: T,
    lifecycle: AppLifecycle,
    observer: Option<AppOperationObserver>,
    progress_observer: Option<AppOperationProgressObserver>,
}

impl<J, D, U, R, O, P, S, T> AppOperationRunner<J, D, U, R, O, P, S, T>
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
    pub fn new(
        journal: J,
        database_provider: D,
        runtime_services: AppRuntimeServices<U, T>,
        oidc_repository: R,
        origin_resolver: O,
        snapshot_repository: P,
        secret_store: S,
    ) -> Self {
        Self {
            journal,
            database_provider,
            runtime_provider: runtime_services.provider,
            oidc_registrar: OidcClientRegistrar::new(oidc_repository, origin_resolver),
            snapshot_repository,
            secret_store,
            runtime_secrets: runtime_services.secrets,
            lifecycle: AppLifecycle::new(),
            observer: None,
            progress_observer: None,
        }
    }

    /// Reports each resource step to an observer. The callback is advisory
    /// and must never affect operation correctness.
    pub fn with_observer(mut self, observer: AppOperationObserver) -> Self {
        self.observer = Some(observer);
        self
    }

    /// Reports live progress while one resource step is executing.
    pub fn with_progress_observer(mut self, observer: AppOperationProgressObserver) -> Self {
        self.progress_observer = Some(observer);
        self
    }

    pub fn install(
        &self,
        manifest: AppManifest,
        state: &mut PlatformState,
        grant_store: &InMemoryGrantStore,
    ) -> Result<AppInstallResult, AppOperationRunnerError> {
        let mut staged = state.clone();
        let app = self
            .lifecycle
            .install(manifest, &mut staged)
            .map_err(AppOperationRunnerError::AppLifecycle)?;
        let started_at = UnixTimestamp::now().map_err(AppOperationRunnerError::Clock)?;
        let operation = AppOperation::for_app(&app, AppOperationKind::Install, started_at)
            .map_err(AppOperationRunnerError::Operation)?;
        let operation_id = *operation.id();

        self.journal
            .create(&operation)
            .map_err(|error| AppOperationRunnerError::Journal(Box::new(error)))?;
        self.apply_install(operation, staged, state, grant_store)?;

        Ok(AppInstallResult { operation_id, app })
    }

    /// Replaces an installation with a newer manifest through the journal.
    ///
    /// Identity, grants, databases and the private data directory stay; the
    /// derived platform registration is rebuilt and the runtime instance is
    /// replaced (removed, then prepared for the new spec). A failed update
    /// compensates the new resources and re-prepares the previous version.
    pub fn update(
        &self,
        installation_id: &InstallationId,
        manifest: AppManifest,
        state: &mut PlatformState,
        grant_store: &InMemoryGrantStore,
    ) -> Result<AppUpdateOutcome, AppOperationRunnerError> {
        let mut staged = state.clone();
        let app = self
            .lifecycle
            .update(installation_id, manifest, &mut staged)
            .map_err(AppOperationRunnerError::AppLifecycle)?
            .app()
            .clone();
        let started_at = UnixTimestamp::now().map_err(AppOperationRunnerError::Clock)?;
        let operation = AppOperation::for_app(&app, AppOperationKind::Update, started_at)
            .map_err(AppOperationRunnerError::Operation)?;
        let operation_id = *operation.id();

        self.journal
            .create(&operation)
            .map_err(|error| AppOperationRunnerError::Journal(Box::new(error)))?;
        self.apply_update(operation, staged, state, grant_store)?;

        Ok(AppUpdateOutcome { operation_id, app })
    }

    pub fn uninstall(
        &self,
        installation_id: &InstallationId,
        state: &mut PlatformState,
        grant_store: &mut InMemoryGrantStore,
    ) -> Result<AppUninstallResult, AppOperationRunnerError> {
        let app = state
            .installed_apps()
            .get_by_installation_id(installation_id)
            .cloned()
            .ok_or(AppOperationRunnerError::AppLifecycle(
                AppLifecycleError::InstallationNotFound,
            ))?;
        let mut staged_state = state.clone();
        let mut staged_grants = grant_store.clone();
        self.lifecycle
            .uninstall(installation_id, &mut staged_state, &mut staged_grants)
            .map_err(AppOperationRunnerError::AppLifecycle)?;
        let started_at = UnixTimestamp::now().map_err(AppOperationRunnerError::Clock)?;
        let operation = AppOperation::for_app(&app, AppOperationKind::Uninstall, started_at)
            .map_err(AppOperationRunnerError::Operation)?;
        let operation_id = *operation.id();

        self.journal
            .create(&operation)
            .map_err(|error| AppOperationRunnerError::Journal(Box::new(error)))?;
        self.apply_uninstall(operation, staged_state, staged_grants, state, grant_store)?;

        Ok(AppUninstallResult { operation_id, app })
    }

    pub fn compensate_install(
        &self,
        operation_id: &AppOperationId,
        state: &mut PlatformState,
        grant_store: &mut InMemoryGrantStore,
    ) -> Result<(), AppOperationRunnerError> {
        let mut operation = self
            .journal
            .find(operation_id)
            .map_err(|error| AppOperationRunnerError::Journal(Box::new(error)))?
            .ok_or(AppOperationRunnerError::OperationNotFound(*operation_id))?;

        if !matches!(
            operation.kind(),
            AppOperationKind::Install | AppOperationKind::Update
        ) {
            return Err(AppOperationRunnerError::UnsupportedOperationKind(
                operation.kind(),
            ));
        }
        match operation.phase() {
            AppOperationPhase::Applying => {
                let at = transition_time(&operation)?;
                operation
                    .begin_compensation(at)
                    .map_err(AppOperationRunnerError::Operation)?;
                self.store_transition(&operation)?;
            }
            AppOperationPhase::Compensating => {}
            phase => return Err(AppOperationRunnerError::UnsupportedOperationPhase(phase)),
        }

        self.compensate_install_operation(operation, state, grant_store)
    }

    pub fn recover_incomplete(
        &self,
        state: &mut PlatformState,
        grant_store: &mut InMemoryGrantStore,
    ) -> Result<AppOperationRecoveryReport, AppOperationRunnerError> {
        let operations = self
            .journal()
            .list_incomplete()
            .map_err(|error| AppOperationRunnerError::Journal(Box::new(error)))?;
        let resumed = operations.len();
        let mut committed = 0;
        let mut compensated = 0;

        for operation in operations {
            let (was_committed, was_compensated) =
                self.recover_operation_record(operation, state, grant_store)?;
            if was_committed {
                committed += 1;
            }
            if was_compensated {
                compensated += 1;
            }
        }

        Ok(AppOperationRecoveryReport {
            resumed,
            committed,
            compensated,
        })
    }

    /// Resumes one specific incomplete operation. Package imports use this so
    /// a stale journal entry from an older unrelated attempt can never block a
    /// new install or be replayed against a different installation.
    pub fn recover_operation(
        &self,
        operation_id: &AppOperationId,
        state: &mut PlatformState,
        grant_store: &mut InMemoryGrantStore,
    ) -> Result<AppOperationRecoveryReport, AppOperationRunnerError> {
        let operation = self
            .journal
            .find(operation_id)
            .map_err(|error| AppOperationRunnerError::Journal(Box::new(error)))?
            .ok_or(AppOperationRunnerError::OperationNotFound(*operation_id))?;
        if operation.is_terminal() {
            return Ok(AppOperationRecoveryReport {
                resumed: 0,
                committed: 0,
                compensated: 0,
            });
        }
        let (committed, compensated) =
            self.recover_operation_record(operation, state, grant_store)?;
        Ok(AppOperationRecoveryReport {
            resumed: 1,
            committed: usize::from(committed),
            compensated: usize::from(compensated),
        })
    }

    fn recover_operation_record(
        &self,
        operation: AppOperation,
        state: &mut PlatformState,
        grant_store: &mut InMemoryGrantStore,
    ) -> Result<(bool, bool), AppOperationRunnerError> {
        match (operation.kind(), operation.phase()) {
            (AppOperationKind::Install, AppOperationPhase::Applying) => {
                // A stale install whose app id is now owned by a different
                // installation can never commit (one install per app id).
                // Compensate only its own installation-scoped resources and
                // leave the current installation untouched.
                let superseded = operation.target_app().is_some_and(|target| {
                    state
                        .installed_apps()
                        .get_by_app_id(target.identity().app_id())
                        .is_some_and(|existing| {
                            existing.installation_id() != target.installation_id()
                        })
                });
                if superseded {
                    self.compensate_install(operation.id(), state, grant_store)?;
                    return Ok((false, true));
                }
                match self.stage_install_target(&operation, state) {
                    Ok(staged) => {
                        self.apply_install(operation, staged, state, grant_store)?;
                        Ok((true, false))
                    }
                    Err(AppOperationRunnerError::AppLifecycle(
                        AppLifecycleError::InstalledAppConflict(_),
                    )) => {
                        // Same conflict can surface when the target app id was
                        // installed concurrently after staging; compensate the
                        // stale operation instead of blocking future installs.
                        self.compensate_install(operation.id(), state, grant_store)?;
                        Ok((false, true))
                    }
                    Err(error) => Err(error),
                }
            }
            (AppOperationKind::Install, AppOperationPhase::Compensating) => {
                self.compensate_install_operation(operation, state, grant_store)?;
                Ok((false, true))
            }
            (AppOperationKind::Uninstall, AppOperationPhase::Applying) => {
                let (staged_state, staged_grants) =
                    self.stage_without_target(&operation, state, grant_store)?;
                self.apply_uninstall(operation, staged_state, staged_grants, state, grant_store)?;
                Ok((true, false))
            }
            (AppOperationKind::Update, AppOperationPhase::Applying) => {
                let staged = self.stage_update_target(&operation, state)?;
                self.apply_update(operation, staged, state, grant_store)?;
                Ok((true, false))
            }
            (AppOperationKind::Update, AppOperationPhase::Compensating) => {
                self.compensate_install_operation(operation, state, grant_store)?;
                Ok((false, true))
            }
            (_, phase) => Err(AppOperationRunnerError::UnsupportedOperationPhase(phase)),
        }
    }

    fn stage_install_target(
        &self,
        operation: &AppOperation,
        state: &PlatformState,
    ) -> Result<PlatformState, AppOperationRunnerError> {
        let target = operation
            .target_app()
            .ok_or_else(|| AppOperationRunnerError::MissingOperationTarget(*operation.id()))?;
        let app = target.installed_app();
        let mut staged = state.clone();

        match staged
            .installed_apps()
            .get_by_installation_id(app.installation_id())
        {
            Some(existing) if existing == app => {}
            Some(_) => {
                return Err(AppOperationRunnerError::RecoveredTargetMismatch(
                    *operation.id(),
                ));
            }
            None => {
                self.lifecycle
                    .restore(app.clone(), &mut staged)
                    .map_err(AppOperationRunnerError::AppLifecycle)?;
            }
        }

        Ok(staged)
    }

    fn apply_update(
        &self,
        operation: AppOperation,
        staged: PlatformState,
        live: &mut PlatformState,
        grant_store: &InMemoryGrantStore,
    ) -> Result<(), AppOperationRunnerError> {
        // The update plan is the install plan: the runtime instance arm
        // replaces the old instance because the operation kind is Update.
        self.apply_install(operation, staged, live, grant_store)
    }

    fn stage_update_target(
        &self,
        operation: &AppOperation,
        state: &PlatformState,
    ) -> Result<PlatformState, AppOperationRunnerError> {
        let target = operation
            .target_app()
            .ok_or_else(|| AppOperationRunnerError::MissingOperationTarget(*operation.id()))?;
        let app = target.installed_app();
        let mut staged = state.clone();
        match staged
            .installed_apps()
            .get_by_installation_id(app.installation_id())
        {
            Some(existing) if existing == app => {}
            Some(_) => {
                // Crash before the commit: the live state still holds the
                // previous version, so replay the recorded update onto it.
                self.lifecycle
                    .update(app.installation_id(), app.manifest().clone(), &mut staged)
                    .map_err(AppOperationRunnerError::AppLifecycle)?;
            }
            None => {
                self.lifecycle
                    .restore(app.clone(), &mut staged)
                    .map_err(AppOperationRunnerError::AppLifecycle)?;
            }
        }
        Ok(staged)
    }

    fn apply_install(
        &self,
        mut operation: AppOperation,
        staged: PlatformState,
        live: &mut PlatformState,
        grant_store: &InMemoryGrantStore,
    ) -> Result<(), AppOperationRunnerError> {
        let app = operation
            .target_app()
            .ok_or_else(|| AppOperationRunnerError::MissingOperationTarget(*operation.id()))?
            .installed_app()
            .clone();
        self.validate_operation_plan(&operation, &app)?;
        let steps = operation.steps().to_vec();

        for step in steps {
            match step.state() {
                AppOperationResourceState::Applied => continue,
                AppOperationResourceState::Pending => {
                    let at = transition_time(&operation)?;
                    operation
                        .begin_resource(step.resource(), at)
                        .map_err(AppOperationRunnerError::Operation)?;
                    self.store_transition(&operation)?;
                }
                AppOperationResourceState::Applying => {}
                state => {
                    return Err(AppOperationRunnerError::UnexpectedResourceState {
                        resource: step.resource(),
                        state,
                    });
                }
            }

            self.apply_resource(&operation, step.resource(), &app, &staged, grant_store)?;

            let at = transition_time(&operation)?;
            operation
                .complete_resource(step.resource(), at)
                .map_err(AppOperationRunnerError::Operation)?;
            self.store_transition(&operation)?;
        }

        let at = transition_time(&operation)?;
        operation
            .commit(at)
            .map_err(AppOperationRunnerError::Operation)?;
        self.store_transition(&operation)?;
        *live = staged;

        Ok(())
    }

    fn apply_uninstall(
        &self,
        mut operation: AppOperation,
        staged_state: PlatformState,
        staged_grants: InMemoryGrantStore,
        live_state: &mut PlatformState,
        live_grants: &mut InMemoryGrantStore,
    ) -> Result<(), AppOperationRunnerError> {
        let app = operation
            .target_app()
            .ok_or_else(|| AppOperationRunnerError::MissingOperationTarget(*operation.id()))?
            .installed_app()
            .clone();
        self.validate_operation_plan(&operation, &app)?;
        let steps = operation.steps().to_vec();

        for step in steps {
            match step.state() {
                AppOperationResourceState::Applied => continue,
                AppOperationResourceState::Pending => {
                    let at = transition_time(&operation)?;
                    operation
                        .begin_resource(step.resource(), at)
                        .map_err(AppOperationRunnerError::Operation)?;
                    self.store_transition(&operation)?;
                }
                AppOperationResourceState::Applying => {}
                state => {
                    return Err(AppOperationRunnerError::UnexpectedResourceState {
                        resource: step.resource(),
                        state,
                    });
                }
            }

            self.apply_uninstall_resource(
                &operation,
                step.resource(),
                &app,
                &staged_state,
                &staged_grants,
            )?;

            let at = transition_time(&operation)?;
            operation
                .complete_resource(step.resource(), at)
                .map_err(AppOperationRunnerError::Operation)?;
            self.store_transition(&operation)?;
        }

        let at = transition_time(&operation)?;
        operation
            .commit(at)
            .map_err(AppOperationRunnerError::Operation)?;
        self.store_transition(&operation)?;
        *live_state = staged_state;
        *live_grants = staged_grants;

        Ok(())
    }

    fn compensate_install_operation(
        &self,
        mut operation: AppOperation,
        live_state: &mut PlatformState,
        live_grants: &mut InMemoryGrantStore,
    ) -> Result<(), AppOperationRunnerError> {
        let app = operation
            .target_app()
            .ok_or_else(|| AppOperationRunnerError::MissingOperationTarget(*operation.id()))?
            .installed_app()
            .clone();
        self.validate_operation_plan(&operation, &app)?;
        let (staged_state, staged_grants) =
            self.stage_without_target(&operation, live_state, live_grants)?;
        let steps = operation.steps().iter().rev().cloned().collect::<Vec<_>>();

        for step in steps {
            match step.state() {
                AppOperationResourceState::Pending | AppOperationResourceState::Compensated => {
                    continue;
                }
                AppOperationResourceState::CompensationPending => {
                    let at = transition_time(&operation)?;
                    operation
                        .begin_resource_compensation(step.resource(), at)
                        .map_err(AppOperationRunnerError::Operation)?;
                    self.store_transition(&operation)?;
                }
                AppOperationResourceState::Compensating => {}
                state => {
                    return Err(AppOperationRunnerError::UnexpectedResourceState {
                        resource: step.resource(),
                        state,
                    });
                }
            }

            self.compensate_install_resource(
                &operation,
                step.resource(),
                &app,
                &staged_state,
                &staged_grants,
            )?;

            let at = transition_time(&operation)?;
            operation
                .complete_resource_compensation(step.resource(), at)
                .map_err(AppOperationRunnerError::Operation)?;
            self.store_transition(&operation)?;
        }

        let at = transition_time(&operation)?;
        operation
            .finish_compensation(at)
            .map_err(AppOperationRunnerError::Operation)?;
        self.store_transition(&operation)?;
        *live_state = staged_state;
        *live_grants = staged_grants;

        // A compensated update leaves the previous installation recorded but
        // without its runtime instance (the update removed it). Restore it,
        // best effort: the app must not silently stay down after a failed
        // upgrade.
        if operation.kind() == AppOperationKind::Update
            && let Some(previous) = live_state
                .installed_apps()
                .get_by_installation_id(app.installation_id())
                .cloned()
        {
            let _ = self.runtime_provider.prepare_installation(&previous);
            if rumahl_core::activates_at_install(&previous) {
                let _ = self.runtime_provider.activate_installation(&previous);
            }
        }

        Ok(())
    }

    fn stage_without_target(
        &self,
        operation: &AppOperation,
        state: &PlatformState,
        grant_store: &InMemoryGrantStore,
    ) -> Result<(PlatformState, InMemoryGrantStore), AppOperationRunnerError> {
        let app = operation
            .target_app()
            .ok_or_else(|| AppOperationRunnerError::MissingOperationTarget(*operation.id()))?
            .installed_app();
        let mut staged_state = state.clone();
        let mut staged_grants = grant_store.clone();

        match staged_state
            .installed_apps()
            .get_by_installation_id(app.installation_id())
        {
            Some(existing) if existing == app => {
                self.lifecycle
                    .uninstall(app.installation_id(), &mut staged_state, &mut staged_grants)
                    .map_err(AppOperationRunnerError::AppLifecycle)?;
            }
            // A compensated update never removed the previous installation:
            // the state already holds it, and only the new resources are
            // undone below.
            Some(_) if operation.kind() == AppOperationKind::Update => {}
            Some(_) => {
                return Err(AppOperationRunnerError::RecoveredTargetMismatch(
                    *operation.id(),
                ));
            }
            None => {
                if staged_state
                    .installed_apps()
                    .get_by_app_id(app.identity().app_id())
                    .is_some()
                    && operation.kind() != AppOperationKind::Install
                {
                    return Err(AppOperationRunnerError::RecoveredTargetMismatch(
                        *operation.id(),
                    ));
                }
                // For a stale install superseded by another installation of
                // the same app id this removes only the stale installation's
                // grants; the current installation stays indexed and intact.
                staged_grants.remove_for_subject(&Identity::App(app.identity().clone()));
            }
        }

        Ok((staged_state, staged_grants))
    }

    fn resource_progress(&self, resource: AppOperationResource) -> RuntimeProgressReporter {
        let observer = self.progress_observer.clone();
        std::sync::Arc::new(move |percent, detail| {
            if let Some(observer) = &observer {
                observer(resource, percent, detail);
            }
        })
    }

    fn apply_resource(
        &self,
        operation: &AppOperation,
        resource: AppOperationResource,
        app: &InstalledApp,
        staged: &PlatformState,
        grant_store: &InMemoryGrantStore,
    ) -> Result<(), AppOperationRunnerError> {
        if let Some(observer) = &self.observer {
            observer(resource);
        }
        match resource {
            AppOperationResource::AppDatabases => {
                let bindings = staged
                    .database_registry()
                    .databases_for_owner(app.identity())
                    .into_iter()
                    .cloned()
                    .collect::<Vec<_>>();
                self.database_provider
                    .provision_installation(&bindings)
                    .map_err(|error| AppOperationRunnerError::DatabaseProvider(Box::new(error)))
            }
            AppOperationResource::RuntimeInstance => {
                // Web apps have no supervisor runtime. Updating one must not
                // ask the supervisor to remove or prepare an instance it never
                // owned; that made every web-app update fail closed.
                let web = app.manifest().runtime().kind() == rumahl_core::RuntimeKind::Web;
                // An update replaces the instance: the supervisor refuses to
                // prepare a second container under the same installation name.
                if operation.kind() == AppOperationKind::Update && !web {
                    // The supervisor refuses to remove an active instance, so
                    // an update follows the uninstall order: deactivate first.
                    self.runtime_provider
                        .deactivate_installation(app.installation_id())
                        .map_err(|error| {
                            AppOperationRunnerError::RuntimeProvider(Box::new(error))
                        })?;
                    self.runtime_provider
                        .remove_installation(app.installation_id())
                        .map_err(|error| {
                            AppOperationRunnerError::RuntimeProvider(Box::new(error))
                        })?;
                }
                let progress = self.resource_progress(resource);
                self.runtime_provider
                    .prepare_installation_with_progress(app, &progress)
                    .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error)))
            }
            AppOperationResource::OidcClient => {
                let registration = self
                    .oidc_registrar
                    .register_or_recover_installed_app(
                        staged,
                        app.installation_id(),
                        operation.started_at(),
                        &self.secret_store,
                    )
                    .map_err(|error: OidcClientProvisioningError<_, _, _>| {
                        AppOperationRunnerError::OidcProvisioning(Box::new(error))
                    })?;

                if let Some(registration) = registration
                    && let Some(secret) = registration.client_secret()
                {
                    self.runtime_secrets
                        .deliver_oidc_client_secret(
                            operation.id(),
                            app,
                            registration.client().client_id(),
                            secret,
                        )
                        .map_err(|error| {
                            AppOperationRunnerError::RuntimeSecretDelivery(Box::new(error))
                        })?;
                }

                Ok(())
            }
            AppOperationResource::RuntimeActivation => {
                if app.manifest().runtime().kind() == rumahl_core::RuntimeKind::Web {
                    return Ok(());
                }
                let progress = self.resource_progress(resource);
                self.runtime_provider
                    .activate_installation_with_progress(app, &progress)
                    .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error)))
            }
            AppOperationResource::PlatformSnapshot => self
                .snapshot_repository
                .store(&PlatformSnapshot::capture(staged, grant_store))
                .map_err(|error| AppOperationRunnerError::SnapshotRepository(Box::new(error))),
        }
    }

    fn apply_uninstall_resource(
        &self,
        operation: &AppOperation,
        resource: AppOperationResource,
        app: &InstalledApp,
        staged_state: &PlatformState,
        staged_grants: &InMemoryGrantStore,
    ) -> Result<(), AppOperationRunnerError> {
        match resource {
            AppOperationResource::AppDatabases => self
                .database_provider
                .retain_installation(app.installation_id())
                .map(|_| ())
                .map_err(|error| AppOperationRunnerError::DatabaseProvider(Box::new(error))),
            AppOperationResource::RuntimeInstance => {
                if app.manifest().runtime().kind() == rumahl_core::RuntimeKind::Web {
                    return Ok(());
                }
                self.runtime_provider
                    .remove_installation(app.installation_id())
                    .map(|_| ())
                    .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error)))
            }
            AppOperationResource::OidcClient => self.remove_oidc_material(operation, app),
            AppOperationResource::RuntimeActivation => {
                if app.manifest().runtime().kind() == rumahl_core::RuntimeKind::Web {
                    return Ok(());
                }
                self.runtime_provider
                    .deactivate_installation(app.installation_id())
                    .map(|_| ())
                    .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error)))
            }
            AppOperationResource::PlatformSnapshot => self
                .snapshot_repository
                .store(&PlatformSnapshot::capture(staged_state, staged_grants))
                .map_err(|error| AppOperationRunnerError::SnapshotRepository(Box::new(error))),
        }
    }

    fn compensate_install_resource(
        &self,
        operation: &AppOperation,
        resource: AppOperationResource,
        app: &InstalledApp,
        staged_state: &PlatformState,
        staged_grants: &InMemoryGrantStore,
    ) -> Result<(), AppOperationRunnerError> {
        match resource {
            AppOperationResource::AppDatabases => self
                .database_provider
                .retain_installation(app.installation_id())
                .map(|_| ())
                .map_err(|error| AppOperationRunnerError::DatabaseProvider(Box::new(error))),
            AppOperationResource::RuntimeInstance => {
                if app.manifest().runtime().kind() == rumahl_core::RuntimeKind::Web {
                    return Ok(());
                }
                self.runtime_provider
                    .remove_installation(app.installation_id())
                    .map(|_| ())
                    .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error)))
            }
            AppOperationResource::OidcClient => {
                // An update reuses the installation's OIDC registration, so an
                // update compensation must not revoke it.
                if operation.kind() == AppOperationKind::Update {
                    Ok(())
                } else {
                    self.remove_oidc_material(operation, app)
                }
            }
            AppOperationResource::RuntimeActivation => {
                if app.manifest().runtime().kind() == rumahl_core::RuntimeKind::Web {
                    return Ok(());
                }
                self.runtime_provider
                    .deactivate_installation(app.installation_id())
                    .map(|_| ())
                    .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error)))
            }
            AppOperationResource::PlatformSnapshot => self
                .snapshot_repository
                .store(&PlatformSnapshot::capture(staged_state, staged_grants))
                .map_err(|error| AppOperationRunnerError::SnapshotRepository(Box::new(error))),
        }
    }

    fn remove_oidc_material(
        &self,
        operation: &AppOperation,
        app: &InstalledApp,
    ) -> Result<(), AppOperationRunnerError> {
        self.runtime_secrets
            .remove_for_installation(operation.id(), app.installation_id())
            .map_err(|error| AppOperationRunnerError::RuntimeSecretDelivery(Box::new(error)))?;
        self.oidc_registrar
            .repository()
            .revoke_for_installation(app.installation_id(), operation.started_at())
            .map_err(|error| AppOperationRunnerError::OidcProvisioning(Box::new(error)))?;
        self.secret_store
            .remove_for_installation(app.installation_id())
            .map(|_| ())
            .map_err(|error| AppOperationRunnerError::OidcProvisioning(Box::new(error)))
    }

    fn store_transition(&self, operation: &AppOperation) -> Result<(), AppOperationRunnerError> {
        self.journal
            .store_transition(operation)
            .map_err(|error| AppOperationRunnerError::Journal(Box::new(error)))
    }

    fn validate_operation_plan(
        &self,
        operation: &AppOperation,
        app: &InstalledApp,
    ) -> Result<(), AppOperationRunnerError> {
        let expected = AppOperation::for_app(app, operation.kind(), operation.started_at())
            .map_err(AppOperationRunnerError::Operation)?;
        let actual_resources = operation
            .steps()
            .iter()
            .map(|step| step.resource())
            .collect::<Vec<_>>();
        let expected_resources = expected
            .steps()
            .iter()
            .map(|step| step.resource())
            .collect::<Vec<_>>();
        if actual_resources != expected_resources {
            return Err(AppOperationRunnerError::UnsupportedOperationPlan(
                *operation.id(),
            ));
        }
        Ok(())
    }

    pub fn journal(&self) -> &J {
        &self.journal
    }

    pub fn database_provider(&self) -> &D {
        &self.database_provider
    }

    pub fn runtime_provider(&self) -> &U {
        &self.runtime_provider
    }

    pub fn oidc_repository(&self) -> &R {
        self.oidc_registrar.repository()
    }

    pub fn snapshot_repository(&self) -> &P {
        &self.snapshot_repository
    }

    pub fn secret_store(&self) -> &S {
        &self.secret_store
    }

    pub fn runtime_secrets(&self) -> &T {
        &self.runtime_secrets
    }
}

impl<U, T> AppRuntimeServices<U, T> {
    pub fn new(provider: U, secrets: T) -> Self {
        Self { provider, secrets }
    }

    pub fn provider(&self) -> &U {
        &self.provider
    }

    pub fn secrets(&self) -> &T {
        &self.secrets
    }
}

impl AppInstallResult {
    pub fn operation_id(&self) -> &AppOperationId {
        &self.operation_id
    }

    pub fn app(&self) -> &InstalledApp {
        &self.app
    }
}

impl AppUninstallResult {
    pub fn operation_id(&self) -> &AppOperationId {
        &self.operation_id
    }

    pub fn app(&self) -> &InstalledApp {
        &self.app
    }
}

impl AppOperationRecoveryReport {
    pub fn resumed(&self) -> usize {
        self.resumed
    }

    pub fn committed(&self) -> usize {
        self.committed
    }

    pub fn compensated(&self) -> usize {
        self.compensated
    }
}

fn transition_time(operation: &AppOperation) -> Result<UnixTimestamp, AppOperationRunnerError> {
    let now = UnixTimestamp::now().map_err(AppOperationRunnerError::Clock)?;
    Ok(std::cmp::max(now, operation.updated_at()))
}

impl fmt::Display for AppOperationRunnerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Clock(error) => write!(f, "app operation clock failed: {error}"),
            Self::AppLifecycle(error) => write!(f, "app lifecycle failed: {error}"),
            Self::Operation(error) => write!(f, "app operation transition failed: {error}"),
            Self::Journal(_) => write!(f, "app operation journal failed"),
            Self::DatabaseProvider(_) => write!(f, "app database provisioning failed"),
            Self::RuntimeProvider(_) => write!(f, "app runtime provisioning failed"),
            Self::OidcProvisioning(_) => write!(f, "OIDC client provisioning failed"),
            Self::SnapshotRepository(_) => write!(f, "platform snapshot persistence failed"),
            Self::RuntimeSecretDelivery(_) => write!(f, "runtime secret delivery failed"),
            Self::OperationNotFound(id) => write!(f, "app operation {id} was not found"),
            Self::MissingOperationTarget(id) => {
                write!(f, "app operation {id} has no durable app target")
            }
            Self::UnsupportedOperationPlan(id) => {
                write!(f, "app operation {id} uses an unsupported resource plan")
            }
            Self::UnsupportedOperationKind(kind) => {
                write!(
                    f,
                    "app operation kind {kind:?} is not supported by the app operation runner"
                )
            }
            Self::UnsupportedOperationPhase(phase) => {
                write!(
                    f,
                    "app operation phase {phase:?} is not supported by the app operation runner"
                )
            }
            Self::UnexpectedResourceState { resource, state } => write!(
                f,
                "app operation resource {resource:?} has unexpected state {state:?}"
            ),
            Self::RecoveredTargetMismatch(id) => {
                write!(
                    f,
                    "recovered app operation {id} conflicts with live platform state"
                )
            }
        }
    }
}

impl Error for AppOperationRunnerError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Clock(error) => Some(error),
            Self::AppLifecycle(error) => Some(error),
            Self::Operation(error) => Some(error),
            Self::Journal(error)
            | Self::DatabaseProvider(error)
            | Self::RuntimeProvider(error)
            | Self::OidcProvisioning(error)
            | Self::SnapshotRepository(error)
            | Self::RuntimeSecretDelivery(error) => Some(error.as_ref()),
            Self::OperationNotFound(_)
            | Self::MissingOperationTarget(_)
            | Self::UnsupportedOperationPlan(_)
            | Self::UnsupportedOperationKind(_)
            | Self::UnsupportedOperationPhase(_)
            | Self::UnexpectedResourceState { .. }
            | Self::RecoveredTargetMismatch(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use rumahl_core::{
        AppDatabaseBinding, AppDatabaseDeclaration, AppDatabaseId, AppDatabaseInstallationState,
        AppId, AppManifestValidator, AppOperationStep, AppRuntimeInstallationState, AppVersion,
        InstallationId, InstalledAppSnapshot, OidcCallbackPath, OidcClientDeclaration,
        OidcClientType, OidcScope, PackagePath, PublisherId, RuntimeDescriptor, RuntimeEndpointId,
        RuntimeEntrypoint, RuntimeEntrypointId, RuntimeLifecycle, SecretId, SecretPurpose,
        SecretRecord, SecretValue,
    };
    use rumahl_oidc_provider::{
        OidcClientId, OidcClientRecord, OidcClientSecret, OidcClientSecretDigest,
    };
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

    #[derive(Default)]
    struct MemoryDatabaseProvider {
        provisioned: RefCell<Vec<InstallationId>>,
    }

    impl AppDatabaseProvider for MemoryDatabaseProvider {
        type Access = ();
        type Error = TestError;

        fn provision_installation(
            &self,
            bindings: &[AppDatabaseBinding],
        ) -> Result<(), Self::Error> {
            let installation_id = *bindings
                .first()
                .ok_or(TestError("empty database bindings"))?
                .owner()
                .installation_id();
            if !self.provisioned.borrow().contains(&installation_id) {
                self.provisioned.borrow_mut().push(installation_id);
            }
            Ok(())
        }

        fn installation_state(
            &self,
            installation_id: &InstallationId,
        ) -> Result<AppDatabaseInstallationState, Self::Error> {
            Ok(if self.provisioned.borrow().contains(installation_id) {
                AppDatabaseInstallationState::Active
            } else {
                AppDatabaseInstallationState::Absent
            })
        }

        fn access(&self, _binding: &AppDatabaseBinding) -> Result<Self::Access, Self::Error> {
            Ok(())
        }

        fn retain_installation(
            &self,
            installation_id: &InstallationId,
        ) -> Result<bool, Self::Error> {
            let before = self.provisioned.borrow().len();
            self.provisioned
                .borrow_mut()
                .retain(|stored| stored != installation_id);
            Ok(before != self.provisioned.borrow().len())
        }

        fn restore_installation(
            &self,
            _installation_id: &InstallationId,
        ) -> Result<bool, Self::Error> {
            Ok(false)
        }
    }

    #[derive(Default)]
    struct MemoryRuntimeProvider {
        runtimes: RefCell<Vec<(InstalledApp, AppRuntimeInstallationState)>>,
        trace: Rc<RefCell<Vec<&'static str>>>,
        fail_next_prepare: Cell<bool>,
    }

    impl AppRuntimeProvider for MemoryRuntimeProvider {
        type Error = TestError;

        fn prepare_installation(&self, app: &InstalledApp) -> Result<(), Self::Error> {
            self.trace.borrow_mut().push("runtime-prepared");
            if self.fail_next_prepare.replace(false) {
                return Err(TestError("injected prepare failure"));
            }
            let mut runtimes = self.runtimes.borrow_mut();
            if let Some((existing, _)) = runtimes
                .iter()
                .find(|(existing, _)| existing.installation_id() == app.installation_id())
            {
                return if existing == app {
                    Ok(())
                } else {
                    Err(TestError("conflicting runtime"))
                };
            }
            runtimes.push((app.clone(), AppRuntimeInstallationState::Prepared));
            Ok(())
        }

        fn activate_installation(&self, app: &InstalledApp) -> Result<(), Self::Error> {
            self.trace.borrow_mut().push("runtime-activated");
            let mut runtimes = self.runtimes.borrow_mut();
            let (existing, state) = runtimes
                .iter_mut()
                .find(|(existing, _)| existing.installation_id() == app.installation_id())
                .ok_or(TestError("runtime is not prepared"))?;
            if existing != app {
                return Err(TestError("conflicting runtime"));
            }
            *state = AppRuntimeInstallationState::Active;
            Ok(())
        }

        fn installation_state(
            &self,
            installation_id: &InstallationId,
        ) -> Result<AppRuntimeInstallationState, Self::Error> {
            Ok(self
                .runtimes
                .borrow()
                .iter()
                .find(|(app, _)| app.installation_id() == installation_id)
                .map(|(_, state)| *state)
                .unwrap_or(AppRuntimeInstallationState::Absent))
        }

        fn deactivate_installation(
            &self,
            installation_id: &InstallationId,
        ) -> Result<bool, Self::Error> {
            self.trace.borrow_mut().push("runtime-deactivated");
            let mut runtimes = self.runtimes.borrow_mut();
            let Some((_, state)) = runtimes
                .iter_mut()
                .find(|(app, _)| app.installation_id() == installation_id)
            else {
                return Ok(false);
            };
            if *state == AppRuntimeInstallationState::Active {
                *state = AppRuntimeInstallationState::Prepared;
                return Ok(true);
            }
            Ok(false)
        }

        fn remove_installation(
            &self,
            installation_id: &InstallationId,
        ) -> Result<bool, Self::Error> {
            self.trace.borrow_mut().push("runtime-removed");
            if self.installation_state(installation_id)? == AppRuntimeInstallationState::Active {
                return Err(TestError("runtime is active"));
            }
            let before = self.runtimes.borrow().len();
            self.runtimes
                .borrow_mut()
                .retain(|(app, _)| app.installation_id() != installation_id);
            Ok(before != self.runtimes.borrow().len())
        }
    }

    #[derive(Default)]
    struct MemoryOidcRepository {
        clients: RefCell<Vec<OidcClientRecord>>,
    }

    impl OidcClientRepository for MemoryOidcRepository {
        type Error = TestError;

        fn insert(&self, client: &OidcClientRecord) -> Result<(), Self::Error> {
            self.clients.borrow_mut().push(client.clone());
            Ok(())
        }

        fn find_active_by_id(
            &self,
            client_id: &OidcClientId,
        ) -> Result<Option<OidcClientRecord>, Self::Error> {
            Ok(self
                .clients
                .borrow()
                .iter()
                .find(|client| client.client_id() == client_id && client.is_active())
                .cloned())
        }

        fn find_active_by_installation(
            &self,
            installation_id: &InstallationId,
        ) -> Result<Option<OidcClientRecord>, Self::Error> {
            Ok(self
                .clients
                .borrow()
                .iter()
                .find(|client| client.installation_id() == installation_id && client.is_active())
                .cloned())
        }

        fn revoke_for_installation(
            &self,
            installation_id: &InstallationId,
            _revoked_at: UnixTimestamp,
        ) -> Result<usize, Self::Error> {
            let before = self.clients.borrow().len();
            self.clients
                .borrow_mut()
                .retain(|client| client.installation_id() != installation_id);
            Ok(before - self.clients.borrow().len())
        }
    }

    struct MemoryOriginResolver;

    impl InstalledAppOriginResolver for MemoryOriginResolver {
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
    struct MemorySnapshotRepository {
        snapshot: RefCell<Option<PlatformSnapshot>>,
    }

    impl PlatformSnapshotRepository for MemorySnapshotRepository {
        type Error = TestError;

        fn load(&self) -> Result<Option<PlatformSnapshot>, Self::Error> {
            Ok(self.snapshot.borrow().clone())
        }

        fn store(&self, snapshot: &PlatformSnapshot) -> Result<(), Self::Error> {
            self.snapshot.replace(Some(snapshot.clone()));
            Ok(())
        }
    }

    struct StoredSecret {
        id: SecretId,
        owner: rumahl_core::AppIdentity,
        purpose: SecretPurpose,
        value: Vec<u8>,
        created_at: UnixTimestamp,
    }

    #[derive(Default)]
    struct MemorySecretStore {
        secrets: RefCell<Vec<StoredSecret>>,
    }

    impl SecretStore for MemorySecretStore {
        type Error = TestError;

        fn insert(&self, secret: &SecretRecord) -> Result<(), Self::Error> {
            if self.secrets.borrow().iter().any(|stored| {
                stored.owner.installation_id() == secret.owner().installation_id()
                    && stored.purpose == *secret.purpose()
            }) {
                return Err(TestError("duplicate secret"));
            }
            self.secrets.borrow_mut().push(StoredSecret {
                id: *secret.id(),
                owner: secret.owner().clone(),
                purpose: secret.purpose().clone(),
                value: secret.value().as_bytes().to_vec(),
                created_at: secret.created_at(),
            });
            Ok(())
        }

        fn find_by_owner_and_purpose(
            &self,
            owner: &rumahl_core::AppIdentity,
            purpose: &SecretPurpose,
        ) -> Result<Option<SecretRecord>, Self::Error> {
            Ok(self
                .secrets
                .borrow()
                .iter()
                .find(|stored| &stored.owner == owner && &stored.purpose == purpose)
                .map(|stored| {
                    SecretRecord::restore(
                        stored.id,
                        stored.owner.clone(),
                        stored.purpose.clone(),
                        SecretValue::new(stored.value.clone()).unwrap(),
                        stored.created_at,
                    )
                }))
        }

        fn remove_for_installation(
            &self,
            installation_id: &InstallationId,
        ) -> Result<usize, Self::Error> {
            let before = self.secrets.borrow().len();
            self.secrets
                .borrow_mut()
                .retain(|stored| stored.owner.installation_id() != installation_id);
            Ok(before - self.secrets.borrow().len())
        }
    }

    #[derive(Clone, PartialEq, Eq)]
    struct DeliveryAttempt {
        operation_id: AppOperationId,
        installation_id: InstallationId,
        client_id: String,
        secret_digest: OidcClientSecretDigest,
    }

    #[derive(Default)]
    struct MemoryRuntimeSecrets {
        fail_next: Cell<bool>,
        fail_next_removal: Cell<bool>,
        attempts: RefCell<Vec<DeliveryAttempt>>,
        removals: RefCell<Vec<(AppOperationId, InstallationId)>>,
        trace: Rc<RefCell<Vec<&'static str>>>,
    }

    impl RuntimeSecretDelivery for MemoryRuntimeSecrets {
        type Error = TestError;

        fn deliver_oidc_client_secret(
            &self,
            operation_id: &AppOperationId,
            app: &InstalledApp,
            client_id: &OidcClientId,
            client_secret: &OidcClientSecret,
        ) -> Result<(), Self::Error> {
            self.trace.borrow_mut().push("secret-delivered");
            self.attempts.borrow_mut().push(DeliveryAttempt {
                operation_id: *operation_id,
                installation_id: *app.installation_id(),
                client_id: client_id.to_string(),
                secret_digest: client_secret.digest(),
            });
            if self.fail_next.replace(false) {
                return Err(TestError("injected delivery failure"));
            }
            Ok(())
        }

        fn remove_for_installation(
            &self,
            operation_id: &AppOperationId,
            installation_id: &InstallationId,
        ) -> Result<(), Self::Error> {
            self.trace.borrow_mut().push("secret-removed");
            self.removals
                .borrow_mut()
                .push((*operation_id, *installation_id));
            if self.fail_next_removal.replace(false) {
                return Err(TestError("injected removal failure"));
            }
            Ok(())
        }
    }

    type TestRunner = AppOperationRunner<
        MemoryJournal,
        MemoryDatabaseProvider,
        MemoryRuntimeProvider,
        MemoryOidcRepository,
        MemoryOriginResolver,
        MemorySnapshotRepository,
        MemorySecretStore,
        MemoryRuntimeSecrets,
    >;

    fn runner() -> TestRunner {
        let trace = Rc::new(RefCell::new(Vec::new()));
        let runtime_services = AppRuntimeServices::new(
            MemoryRuntimeProvider {
                runtimes: RefCell::new(Vec::new()),
                trace: Rc::clone(&trace),
                fail_next_prepare: Cell::new(false),
            },
            MemoryRuntimeSecrets {
                fail_next: Cell::new(false),
                fail_next_removal: Cell::new(false),
                attempts: RefCell::new(Vec::new()),
                removals: RefCell::new(Vec::new()),
                trace,
            },
        );
        AppOperationRunner::new(
            MemoryJournal::default(),
            MemoryDatabaseProvider::default(),
            runtime_services,
            MemoryOidcRepository::default(),
            MemoryOriginResolver,
            MemorySnapshotRepository::default(),
            MemorySecretStore::default(),
        )
    }

    fn container_manifest() -> AppManifest {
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
        // A service that runs in the background: it activates at install.
        manifest.set_lifecycle(RuntimeLifecycle::AlwaysOn);
        manifest
            .add_database(AppDatabaseDeclaration::new(
                AppDatabaseId::parse("primary").unwrap(),
            ))
            .unwrap();
        manifest
            .declare_oidc_client(
                OidcClientDeclaration::new(
                    OidcClientType::Confidential,
                    RuntimeEntrypointId::parse("main").unwrap(),
                    OidcCallbackPath::parse("/oidc/callback").unwrap(),
                    vec![OidcScope::OpenId, OidcScope::Profile],
                )
                .unwrap(),
            )
            .unwrap();
        manifest
    }

    fn on_demand_container_manifest() -> AppManifest {
        let mut runtime = RuntimeDescriptor::container();
        runtime
            .add_entrypoint(RuntimeEntrypoint::container_artifact(
                RuntimeEntrypointId::parse("service").unwrap(),
                PackagePath::parse("runtime/server.oci").unwrap(),
            ))
            .unwrap();
        // On-demand by default: it starts when opened, not at install.
        AppManifest::new(
            AppId::parse("com.rumahl.weather").unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Weather",
            runtime,
        )
        .unwrap()
    }

    #[test]
    fn a_stale_install_superseded_by_another_installation_is_compensated() {
        let runner = runner();
        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();
        let stale =
            InstalledApp::create(container_manifest(), &AppManifestValidator::new()).unwrap();
        let stale_operation = AppOperation::for_app(
            &stale,
            AppOperationKind::Install,
            UnixTimestamp::from_seconds(1),
        )
        .unwrap();
        runner.journal().create(&stale_operation).unwrap();

        // A later successful install of the same app id owns the registry now.
        let installed = runner
            .install(container_manifest(), &mut state, &grants)
            .unwrap();
        assert_eq!(state.installed_apps().len(), 1);
        assert_ne!(installed.app().installation_id(), stale.installation_id());

        let report = runner.recover_incomplete(&mut state, &mut grants).unwrap();
        assert_eq!(report.compensated(), 1);
        assert_eq!(state.installed_apps().len(), 1);
        assert_eq!(
            state.installed_apps().apps()[0].installation_id(),
            installed.app().installation_id()
        );
        assert_eq!(
            runner
                .journal()
                .find(stale_operation.id())
                .unwrap()
                .unwrap()
                .phase(),
            AppOperationPhase::Compensated
        );
    }

    #[test]
    fn installs_all_resources_and_commits_before_publishing_live_state() {
        let runner = runner();
        let mut state = PlatformState::new();
        let grants = InMemoryGrantStore::new();

        let result = runner
            .install(container_manifest(), &mut state, &grants)
            .unwrap();

        assert_eq!(state.installed_apps().len(), 1);
        assert_eq!(runner.database_provider().provisioned.borrow().len(), 1);
        assert_eq!(
            runner
                .runtime_provider()
                .installation_state(result.app().installation_id())
                .unwrap(),
            AppRuntimeInstallationState::Active
        );
        assert_eq!(runner.oidc_repository().clients.borrow().len(), 1);
        assert_eq!(runner.secret_store().secrets.borrow().len(), 1);
        assert_eq!(runner.runtime_secrets().attempts.borrow().len(), 1);
        assert_eq!(
            runner.runtime_provider().trace.borrow().as_slice(),
            ["runtime-prepared", "secret-delivered", "runtime-activated"]
        );
        assert_eq!(
            runner
                .journal()
                .find(result.operation_id())
                .unwrap()
                .unwrap()
                .phase(),
            AppOperationPhase::Committed
        );
        assert_eq!(
            runner
                .snapshot_repository()
                .load()
                .unwrap()
                .unwrap()
                .installed_apps()
                .len(),
            1
        );
    }

    #[test]
    fn updates_in_place_replacing_the_runtime_instance() {
        let runner = runner();
        let mut state = PlatformState::new();
        let grants = InMemoryGrantStore::new();
        let installed = runner
            .install(container_manifest(), &mut state, &grants)
            .unwrap();
        let installation_id = *installed.app().installation_id();
        runner.runtime_provider().trace.borrow_mut().clear();

        let mut next = container_manifest();
        next.set_version(AppVersion::new(1, 1, 0));
        let outcome = runner
            .update(&installation_id, next, &mut state, &grants)
            .unwrap();

        assert_eq!(outcome.operation_id(), &{
            let op = runner.journal().operations.borrow();
            *op.last().unwrap().id()
        });
        assert_eq!(outcome.app().installation_id(), &installation_id);
        assert_eq!(state.installed_apps().len(), 1);
        assert_eq!(
            state.installed_apps().apps()[0].manifest().version(),
            &AppVersion::new(1, 1, 0)
        );
        // The runtime instance was replaced: deactivated, removed, prepared
        // and activated again.
        assert_eq!(
            runner.runtime_provider().trace.borrow().as_slice(),
            [
                "runtime-deactivated",
                "runtime-removed",
                "runtime-prepared",
                "secret-delivered",
                "runtime-activated"
            ]
        );
        assert_eq!(
            runner
                .journal()
                .find(outcome.operation_id())
                .unwrap()
                .unwrap()
                .kind(),
            AppOperationKind::Update
        );
        assert_eq!(
            runner
                .journal()
                .find(outcome.operation_id())
                .unwrap()
                .unwrap()
                .phase(),
            AppOperationPhase::Committed
        );
    }

    #[test]
    fn a_failed_update_resumes_forward_and_can_be_compensated() {
        let runner = runner();
        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();
        let installed = runner
            .install(container_manifest(), &mut state, &grants)
            .unwrap();
        let installation_id = *installed.app().installation_id();
        runner.runtime_provider().trace.borrow_mut().clear();
        // The next prepare fails: the update stays journaled in Applying and
        // the previous version remains live.
        runner.runtime_provider().fail_next_prepare.set(true);

        let mut next = container_manifest();
        next.set_version(AppVersion::new(1, 1, 0));
        let error = runner
            .update(&installation_id, next, &mut state, &grants)
            .unwrap_err();

        assert!(matches!(error, AppOperationRunnerError::RuntimeProvider(_)));
        assert_eq!(state.installed_apps().len(), 1);
        assert_eq!(
            state.installed_apps().apps()[0].manifest().version(),
            &AppVersion::new(1, 0, 0)
        );
        let operation = runner.journal().list_incomplete().unwrap();
        assert_eq!(operation.len(), 1);
        assert_eq!(operation[0].kind(), AppOperationKind::Update);
        assert_eq!(operation[0].phase(), AppOperationPhase::Applying);

        // Recovery replays the update forward once the runtime is available.
        let report = runner.recover_incomplete(&mut state, &mut grants).unwrap();
        assert_eq!(report.committed(), 1);
        assert_eq!(
            state.installed_apps().apps()[0].manifest().version(),
            &AppVersion::new(1, 1, 0)
        );
        assert_eq!(
            runner
                .runtime_provider()
                .installation_state(&installation_id)
                .unwrap(),
            AppRuntimeInstallationState::Active
        );
        assert!(runner.journal().list_incomplete().unwrap().is_empty());
    }

    #[test]
    fn compensating_a_failed_update_restores_the_previous_runtime() {
        let runner = runner();
        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();
        let installed = runner
            .install(container_manifest(), &mut state, &grants)
            .unwrap();
        let installation_id = *installed.app().installation_id();
        runner.runtime_provider().trace.borrow_mut().clear();
        runner.runtime_provider().fail_next_prepare.set(true);

        let mut next = container_manifest();
        next.set_version(AppVersion::new(1, 1, 0));
        let _ = runner
            .update(&installation_id, next, &mut state, &grants)
            .unwrap_err();
        let operation_id = *runner.journal().list_incomplete().unwrap()[0].id();
        runner.runtime_provider().trace.borrow_mut().clear();

        runner
            .compensate_install(&operation_id, &mut state, &mut grants)
            .unwrap();

        let trace = runner.runtime_provider().trace.borrow().clone();
        assert!(trace.contains(&"runtime-removed"));
        assert_eq!(trace.last(), Some(&"runtime-activated"));
        assert_eq!(
            runner
                .runtime_provider()
                .installation_state(&installation_id)
                .unwrap(),
            AppRuntimeInstallationState::Active
        );
        let operation = runner.journal().find(&operation_id).unwrap().unwrap();
        assert_eq!(operation.phase(), AppOperationPhase::Compensated);
    }

    #[test]
    fn resumes_after_secret_delivery_failure_with_same_client_and_secret() {
        let runner = runner();
        runner.runtime_secrets().fail_next.set(true);
        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();

        let error = runner
            .install(container_manifest(), &mut state, &grants)
            .unwrap_err();

        assert!(matches!(
            error,
            AppOperationRunnerError::RuntimeSecretDelivery(_)
        ));
        assert!(state.installed_apps().is_empty());
        let incomplete = runner.journal().list_incomplete().unwrap();
        assert_eq!(incomplete.len(), 1);
        let oidc_step = incomplete[0]
            .steps()
            .iter()
            .find(|step: &&AppOperationStep| step.resource() == AppOperationResource::OidcClient)
            .unwrap();
        assert_eq!(oidc_step.state(), AppOperationResourceState::Applying);

        let report = runner.recover_incomplete(&mut state, &mut grants).unwrap();

        assert_eq!(report.resumed(), 1);
        assert_eq!(report.committed(), 1);
        assert_eq!(report.compensated(), 0);
        assert_eq!(state.installed_apps().len(), 1);
        let attempts = runner.runtime_secrets().attempts.borrow();
        assert_eq!(attempts.len(), 2);
        assert!(attempts[0] == attempts[1]);
        assert_eq!(runner.oidc_repository().clients.borrow().len(), 1);
        assert_eq!(runner.secret_store().secrets.borrow().len(), 1);
        assert!(runner.journal().list_incomplete().unwrap().is_empty());
    }

    #[test]
    fn rejects_legacy_recovery_plan_without_runtime_before_side_effects() {
        let runner = runner();
        let app = InstalledApp::create(container_manifest(), &AppManifestValidator::new()).unwrap();
        let timestamp = UnixTimestamp::from_seconds(10);
        let operation = AppOperation::restore_for_app(
            AppOperationId::new(),
            *app.installation_id(),
            AppOperationKind::Install,
            AppOperationPhase::Applying,
            vec![
                AppOperation::restored_step(
                    AppOperationResource::AppDatabases,
                    AppOperationResourceState::Pending,
                ),
                AppOperation::restored_step(
                    AppOperationResource::OidcClient,
                    AppOperationResourceState::Pending,
                ),
                AppOperation::restored_step(
                    AppOperationResource::PlatformSnapshot,
                    AppOperationResourceState::Pending,
                ),
            ],
            0,
            timestamp,
            timestamp,
            InstalledAppSnapshot::capture(&app),
        )
        .unwrap();
        let operation_id = *operation.id();
        runner.journal().create(&operation).unwrap();
        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();

        let error = runner
            .recover_incomplete(&mut state, &mut grants)
            .unwrap_err();

        assert!(matches!(
            error,
            AppOperationRunnerError::UnsupportedOperationPlan(id) if id == operation_id
        ));
        assert!(runner.database_provider().provisioned.borrow().is_empty());
        assert_eq!(
            runner
                .runtime_provider()
                .installation_state(app.installation_id())
                .unwrap(),
            AppRuntimeInstallationState::Absent
        );
        assert!(runner.oidc_repository().clients.borrow().is_empty());
    }

    #[test]
    fn on_demand_container_apps_prepare_but_do_not_activate_at_install() {
        let runner = runner();
        let mut state = PlatformState::new();
        let grants = InMemoryGrantStore::new();

        let result = runner
            .install(on_demand_container_manifest(), &mut state, &grants)
            .unwrap();

        assert_eq!(
            runner
                .runtime_provider()
                .installation_state(result.app().installation_id())
                .unwrap(),
            AppRuntimeInstallationState::Prepared
        );
        assert!(
            !runner
                .runtime_provider()
                .trace
                .borrow()
                .contains(&"runtime-activated"),
            "an on-demand app must not activate at install"
        );
    }

    #[test]
    fn uninstalls_all_resources_and_commits_removed_snapshot() {
        let runner = runner();
        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();
        let installed = runner
            .install(container_manifest(), &mut state, &grants)
            .unwrap();

        let result = runner
            .uninstall(installed.app().installation_id(), &mut state, &mut grants)
            .unwrap();

        assert_eq!(result.app(), installed.app());
        assert!(state.installed_apps().is_empty());
        assert!(runner.database_provider().provisioned.borrow().is_empty());
        assert_eq!(
            runner
                .runtime_provider()
                .installation_state(installed.app().installation_id())
                .unwrap(),
            AppRuntimeInstallationState::Absent
        );
        assert!(runner.oidc_repository().clients.borrow().is_empty());
        assert!(runner.secret_store().secrets.borrow().is_empty());
        assert_eq!(runner.runtime_secrets().removals.borrow().len(), 1);
        assert_eq!(
            runner.runtime_provider().trace.borrow().as_slice(),
            [
                "runtime-prepared",
                "secret-delivered",
                "runtime-activated",
                "runtime-deactivated",
                "secret-removed",
                "runtime-removed",
            ]
        );
        assert!(
            runner
                .snapshot_repository()
                .load()
                .unwrap()
                .unwrap()
                .installed_apps()
                .is_empty()
        );
        assert_eq!(
            runner
                .journal()
                .find(result.operation_id())
                .unwrap()
                .unwrap()
                .phase(),
            AppOperationPhase::Committed
        );
    }

    #[test]
    fn compensates_failed_install_in_reverse_resource_order() {
        let runner = runner();
        runner.runtime_secrets().fail_next.set(true);
        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();

        runner
            .install(container_manifest(), &mut state, &grants)
            .unwrap_err();
        let incomplete = runner.journal().list_incomplete().unwrap();
        let operation_id = *incomplete[0].id();
        let installation_id = *incomplete[0].installation_id();

        runner
            .compensate_install(&operation_id, &mut state, &mut grants)
            .unwrap();

        assert!(state.installed_apps().is_empty());
        assert!(runner.database_provider().provisioned.borrow().is_empty());
        assert_eq!(
            runner
                .runtime_provider()
                .installation_state(&installation_id)
                .unwrap(),
            AppRuntimeInstallationState::Absent
        );
        assert!(runner.oidc_repository().clients.borrow().is_empty());
        assert!(runner.secret_store().secrets.borrow().is_empty());
        assert_eq!(runner.runtime_secrets().removals.borrow().len(), 1);
        assert_eq!(
            runner
                .journal()
                .find(&operation_id)
                .unwrap()
                .unwrap()
                .phase(),
            AppOperationPhase::Compensated
        );
        assert!(runner.journal().list_incomplete().unwrap().is_empty());
    }

    #[test]
    fn resumes_interrupted_install_compensation() {
        let runner = runner();
        runner.runtime_secrets().fail_next.set(true);
        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();

        runner
            .install(container_manifest(), &mut state, &grants)
            .unwrap_err();
        let operation_id = *runner.journal().list_incomplete().unwrap()[0].id();
        runner.runtime_secrets().fail_next_removal.set(true);

        let error = runner
            .compensate_install(&operation_id, &mut state, &mut grants)
            .unwrap_err();
        assert!(matches!(
            error,
            AppOperationRunnerError::RuntimeSecretDelivery(_)
        ));

        let report = runner.recover_incomplete(&mut state, &mut grants).unwrap();

        assert_eq!(report.resumed(), 1);
        assert_eq!(report.committed(), 0);
        assert_eq!(report.compensated(), 1);
        assert!(state.installed_apps().is_empty());
        assert!(runner.database_provider().provisioned.borrow().is_empty());
        assert!(runner.oidc_repository().clients.borrow().is_empty());
        assert!(runner.secret_store().secrets.borrow().is_empty());
        assert_eq!(runner.runtime_secrets().removals.borrow().len(), 2);
        assert_eq!(
            runner
                .journal()
                .find(&operation_id)
                .unwrap()
                .unwrap()
                .phase(),
            AppOperationPhase::Compensated
        );
    }
}
