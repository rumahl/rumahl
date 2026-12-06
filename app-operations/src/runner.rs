use std::error::Error;
use std::fmt;

use rumahl_core::{
    AppDatabaseProvider, AppLifecycle, AppLifecycleError, AppManifest, AppOperation,
    AppOperationError, AppOperationId, AppOperationKind, AppOperationPhase, AppOperationRepository,
    AppOperationResource, AppOperationResourceState, AppRuntimeProvider, Identity,
    InMemoryGrantStore, InstallationId, InstalledApp, PlatformSnapshot, PlatformSnapshotRepository,
    PlatformState, RuntimeKind, RuntimeLifecycle, SecretStore, UnixTimestamp, UnixTimestampError,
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
pub struct AppUpdateResult {
    operation_id: AppOperationId,
    app: InstalledApp,
}

#[derive(Debug, Clone)]
pub struct AppUninstallResult {
    operation_id: AppOperationId,
    app: InstalledApp,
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
    PreviousTargetMissing(InstallationId),
    RuntimeUnhealthy(InstallationId),
}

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
        }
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

    pub fn update(
        &self,
        manifest: AppManifest,
        installation_id: &InstallationId,
        state: &mut PlatformState,
        grant_store: &mut InMemoryGrantStore,
    ) -> Result<AppUpdateResult, AppOperationRunnerError> {
        let mut staged = state.clone();
        let app = self
            .lifecycle
            .update(manifest, installation_id, &mut staged)
            .map_err(AppOperationRunnerError::AppLifecycle)?;
        let started_at = UnixTimestamp::now().map_err(AppOperationRunnerError::Clock)?;
        let operation = AppOperation::for_app(&app, AppOperationKind::Update, started_at)
            .map_err(AppOperationRunnerError::Operation)?;
        let operation_id = *operation.id();

        self.journal
            .create(&operation)
            .map_err(|error| AppOperationRunnerError::Journal(Box::new(error)))?;
        match self.apply_update(operation, staged, state, grant_store) {
            Ok(()) => Ok(AppUpdateResult { operation_id, app }),
            Err(error) => {
                if matches!(error, AppOperationRunnerError::RuntimeUnhealthy(_)) {
                    self.compensate_update(&operation_id, state, grant_store)?;
                }
                Err(error)
            }
        }
    }

    pub fn compensate_update(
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

        if operation.kind() != AppOperationKind::Update {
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

        self.compensate_update_operation(operation, state, grant_store)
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

        if operation.kind() != AppOperationKind::Install {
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
            .journal
            .list_incomplete()
            .map_err(|error| AppOperationRunnerError::Journal(Box::new(error)))?;
        let resumed = operations.len();
        let mut committed = 0;
        let mut compensated = 0;

        for operation in operations {
            match (operation.kind(), operation.phase()) {
                (AppOperationKind::Install, AppOperationPhase::Applying) => {
                    let staged = self.stage_install_target(&operation, state)?;
                    self.apply_install(operation, staged, state, grant_store)?;
                    committed += 1;
                }
                (AppOperationKind::Install, AppOperationPhase::Compensating) => {
                    self.compensate_install_operation(operation, state, grant_store)?;
                    compensated += 1;
                }
                (AppOperationKind::Uninstall, AppOperationPhase::Applying) => {
                    let (staged_state, staged_grants) =
                        self.stage_without_target(&operation, state, grant_store)?;
                    self.apply_uninstall(
                        operation,
                        staged_state,
                        staged_grants,
                        state,
                        grant_store,
                    )?;
                    committed += 1;
                }
                (AppOperationKind::Update, AppOperationPhase::Applying) => {
                    let operation_id = *operation.id();
                    let staged = self.stage_update_target(&operation, state)?;
                    match self.apply_update(operation, staged, state, grant_store) {
                        Ok(()) => committed += 1,
                        Err(error @ AppOperationRunnerError::RuntimeUnhealthy(_)) => {
                            self.compensate_update(&operation_id, state, grant_store)?;
                            compensated += 1;
                            let _ = error;
                        }
                        Err(error) => return Err(error),
                    }
                }
                (AppOperationKind::Update, AppOperationPhase::Compensating) => {
                    self.compensate_update_operation(operation, state, grant_store)?;
                    compensated += 1;
                }
                (_, phase) => {
                    return Err(AppOperationRunnerError::UnsupportedOperationPhase(phase));
                }
            }
        }

        Ok(AppOperationRecoveryReport {
            resumed,
            committed,
            compensated,
        })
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
                let updated = self
                    .lifecycle
                    .update(app.manifest().clone(), app.installation_id(), &mut staged)
                    .map_err(AppOperationRunnerError::AppLifecycle)?;
                if &updated != app {
                    return Err(AppOperationRunnerError::RecoveredTargetMismatch(
                        *operation.id(),
                    ));
                }
            }
            None => {
                return Err(AppOperationRunnerError::PreviousTargetMissing(
                    *app.installation_id(),
                ));
            }
        }

        Ok(staged)
    }

    fn apply_update(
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

            self.apply_update_resource(&operation, step.resource(), &app, &staged, grant_store)?;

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

        // Cleanup is outside the durable journal; the new version is already
        // committed, so a failed cleanup must not roll the update back.
        let _ = self.database_provider.finish_update(app.installation_id());

        Ok(())
    }

    fn compensate_update_operation(
        &self,
        mut operation: AppOperation,
        live_state: &mut PlatformState,
        _live_grants: &mut InMemoryGrantStore,
    ) -> Result<(), AppOperationRunnerError> {
        let app = operation
            .target_app()
            .ok_or_else(|| AppOperationRunnerError::MissingOperationTarget(*operation.id()))?
            .installed_app()
            .clone();
        self.validate_operation_plan(&operation, &app)?;
        let previous = live_state
            .installed_apps()
            .get_by_installation_id(app.installation_id())
            .cloned()
            .ok_or(AppOperationRunnerError::PreviousTargetMissing(
                *app.installation_id(),
            ))?;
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

            self.compensate_update_resource(step.resource(), &app, &previous, live_state)?;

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

        Ok(())
    }

    fn apply_update_resource(
        &self,
        operation: &AppOperation,
        resource: AppOperationResource,
        app: &InstalledApp,
        staged: &PlatformState,
        grant_store: &InMemoryGrantStore,
    ) -> Result<(), AppOperationRunnerError> {
        match resource {
            AppOperationResource::AppDatabases => {
                self.database_provider
                    .backup_for_update(app.installation_id())
                    .map_err(|error| AppOperationRunnerError::DatabaseProvider(Box::new(error)))?;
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
                // The previous runtime must be stopped before its replacement
                // is prepared. Deactivation is idempotent for an absent or
                // already stopped runtime.
                self.runtime_provider
                    .deactivate_installation(app.installation_id())
                    .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error)))?;
                self.runtime_provider
                    .remove_installation(app.installation_id())
                    .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error)))?;
                self.runtime_provider
                    .prepare_installation(app)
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
                self.runtime_provider
                    .activate_installation(app)
                    .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error)))?;
                let needs_probe = app.manifest().runtime().kind() != RuntimeKind::Web
                    && activates_at_install(app);
                if needs_probe {
                    let healthy = self.runtime_provider.health_check(app).map_err(|error| {
                        AppOperationRunnerError::RuntimeProvider(Box::new(error))
                    })?;
                    if !healthy {
                        return Err(AppOperationRunnerError::RuntimeUnhealthy(
                            *app.installation_id(),
                        ));
                    }
                }
                Ok(())
            }
            AppOperationResource::PlatformSnapshot => self
                .snapshot_repository
                .store(&PlatformSnapshot::capture(staged, grant_store))
                .map_err(|error| AppOperationRunnerError::SnapshotRepository(Box::new(error))),
        }
    }

    fn compensate_update_resource(
        &self,
        resource: AppOperationResource,
        app: &InstalledApp,
        previous: &InstalledApp,
        live_state: &PlatformState,
    ) -> Result<(), AppOperationRunnerError> {
        match resource {
            AppOperationResource::AppDatabases => {
                self.database_provider
                    .restore_after_failed_update(app.installation_id())
                    .map_err(|error| AppOperationRunnerError::DatabaseProvider(Box::new(error)))?;
                let bindings = live_state
                    .database_registry()
                    .databases_for_owner(previous.identity())
                    .into_iter()
                    .cloned()
                    .collect::<Vec<_>>();
                self.database_provider
                    .provision_installation(&bindings)
                    .map_err(|error| AppOperationRunnerError::DatabaseProvider(Box::new(error)))
            }
            AppOperationResource::RuntimeInstance => {
                self.runtime_provider
                    .remove_installation(app.installation_id())
                    .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error)))?;
                self.runtime_provider
                    .prepare_installation(previous)
                    .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error)))?;
                if activates_at_install(previous) {
                    self.runtime_provider
                        .activate_installation(previous)
                        .map_err(|error| {
                            AppOperationRunnerError::RuntimeProvider(Box::new(error))
                        })?;
                }
                Ok(())
            }
            AppOperationResource::OidcClient => {
                // The update policy keeps the OIDC declaration stable; the
                // existing client is reused, so there is nothing to undo.
                Ok(())
            }
            AppOperationResource::RuntimeActivation => self
                .runtime_provider
                .deactivate_installation(app.installation_id())
                .map(|_| ())
                .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error))),
            AppOperationResource::PlatformSnapshot => Ok(()),
        }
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
                {
                    return Err(AppOperationRunnerError::RecoveredTargetMismatch(
                        *operation.id(),
                    ));
                }
                staged_grants.remove_for_subject(&Identity::App(app.identity().clone()));
            }
        }

        Ok((staged_state, staged_grants))
    }

    fn apply_resource(
        &self,
        operation: &AppOperation,
        resource: AppOperationResource,
        app: &InstalledApp,
        staged: &PlatformState,
        grant_store: &InMemoryGrantStore,
    ) -> Result<(), AppOperationRunnerError> {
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
            AppOperationResource::RuntimeInstance => self
                .runtime_provider
                .prepare_installation(app)
                .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error))),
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
            AppOperationResource::RuntimeActivation => self
                .runtime_provider
                .activate_installation(app)
                .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error))),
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
            AppOperationResource::RuntimeInstance => self
                .runtime_provider
                .remove_installation(app.installation_id())
                .map(|_| ())
                .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error))),
            AppOperationResource::OidcClient => self.remove_oidc_material(operation, app),
            AppOperationResource::RuntimeActivation => self
                .runtime_provider
                .deactivate_installation(app.installation_id())
                .map(|_| ())
                .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error))),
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
            AppOperationResource::RuntimeInstance => self
                .runtime_provider
                .remove_installation(app.installation_id())
                .map(|_| ())
                .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error))),
            AppOperationResource::OidcClient => self.remove_oidc_material(operation, app),
            AppOperationResource::RuntimeActivation => self
                .runtime_provider
                .deactivate_installation(app.installation_id())
                .map(|_| ())
                .map_err(|error| AppOperationRunnerError::RuntimeProvider(Box::new(error))),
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

impl AppUpdateResult {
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

fn activates_at_install(app: &InstalledApp) -> bool {
    !(app.manifest().runtime().kind() == RuntimeKind::Container
        && app.manifest().lifecycle() == RuntimeLifecycle::OnDemand)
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
            Self::PreviousTargetMissing(id) => {
                write!(f, "app update cannot find the previous installation {id}")
            }
            Self::RuntimeUnhealthy(id) => {
                write!(
                    f,
                    "app runtime {id} did not become healthy after activation"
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
            | Self::RecoveredTargetMismatch(_)
            | Self::PreviousTargetMissing(_)
            | Self::RuntimeUnhealthy(_) => None,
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
        backups: RefCell<Vec<InstallationId>>,
        restores: RefCell<Vec<InstallationId>>,
        finishes: RefCell<Vec<InstallationId>>,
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

        fn backup_for_update(&self, installation_id: &InstallationId) -> Result<bool, Self::Error> {
            self.backups.borrow_mut().push(*installation_id);
            Ok(true)
        }

        fn restore_after_failed_update(
            &self,
            installation_id: &InstallationId,
        ) -> Result<bool, Self::Error> {
            self.restores.borrow_mut().push(*installation_id);
            Ok(true)
        }

        fn finish_update(&self, installation_id: &InstallationId) -> Result<bool, Self::Error> {
            self.finishes.borrow_mut().push(*installation_id);
            Ok(true)
        }
    }

    #[derive(Default)]
    struct MemoryRuntimeProvider {
        runtimes: RefCell<Vec<(InstalledApp, AppRuntimeInstallationState)>>,
        trace: Rc<RefCell<Vec<&'static str>>>,
        fail_next_prepare: Cell<bool>,
        fail_health: Cell<bool>,
    }

    impl AppRuntimeProvider for MemoryRuntimeProvider {
        type Error = TestError;

        fn prepare_installation(&self, app: &InstalledApp) -> Result<(), Self::Error> {
            if self.fail_next_prepare.replace(false) {
                return Err(TestError("prepare failed"));
            }
            self.trace.borrow_mut().push("runtime-prepared");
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

        fn health_check(&self, _app: &InstalledApp) -> Result<bool, Self::Error> {
            Ok(!self.fail_health.get())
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
                fail_health: Cell::new(false),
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
        container_manifest_at(AppVersion::new(1, 0, 0))
    }

    fn container_manifest_at(version: AppVersion) -> AppManifest {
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
            version,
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
    fn updates_container_in_place_and_keeps_installation_identity() {
        let runner = runner();
        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();
        let first = runner
            .install(container_manifest(), &mut state, &grants)
            .unwrap();
        let installation_id = *first.app().installation_id();

        let updated = runner
            .update(
                container_manifest_at(AppVersion::new(1, 1, 0)),
                &installation_id,
                &mut state,
                &mut grants,
            )
            .unwrap();

        assert_eq!(updated.app().installation_id(), &installation_id);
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
        assert_eq!(
            runner
                .runtime_provider()
                .installation_state(&installation_id)
                .unwrap(),
            AppRuntimeInstallationState::Active
        );
        assert_eq!(
            runner
                .journal()
                .find(updated.operation_id())
                .unwrap()
                .unwrap()
                .phase(),
            AppOperationPhase::Committed
        );
        assert_eq!(runner.database_provider().backups.borrow().len(), 1);
        assert_eq!(runner.database_provider().finishes.borrow().len(), 1);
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
    fn update_health_failure_restores_previous_runtime_and_database() {
        let runner = runner();
        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();
        let first = runner
            .install(container_manifest(), &mut state, &grants)
            .unwrap();
        let installation_id = *first.app().installation_id();
        runner.runtime_provider().fail_health.set(true);

        let error = runner
            .update(
                container_manifest_at(AppVersion::new(1, 1, 0)),
                &installation_id,
                &mut state,
                &mut grants,
            )
            .unwrap_err();

        assert!(matches!(
            error,
            AppOperationRunnerError::RuntimeUnhealthy(id) if id == installation_id
        ));
        assert_eq!(
            state
                .installed_apps()
                .get_by_installation_id(&installation_id)
                .unwrap()
                .manifest()
                .version(),
            &AppVersion::new(1, 0, 0)
        );
        assert_eq!(
            runner
                .runtime_provider()
                .installation_state(&installation_id)
                .unwrap(),
            AppRuntimeInstallationState::Active
        );
        let runtimes = runner.runtime_provider().runtimes.borrow();
        assert_eq!(
            runtimes[0].0.manifest().version(),
            &AppVersion::new(1, 0, 0)
        );
        drop(runtimes);
        assert_eq!(runner.database_provider().restores.borrow().len(), 1);
        let operations = runner.journal().list_incomplete().unwrap();
        assert!(operations.is_empty());
        assert_eq!(
            runner
                .journal()
                .find(first.operation_id())
                .unwrap()
                .unwrap()
                .phase(),
            AppOperationPhase::Committed
        );
    }

    #[test]
    fn update_resumes_after_a_failed_runtime_prepare() {
        let runner = runner();
        let mut state = PlatformState::new();
        let mut grants = InMemoryGrantStore::new();
        let first = runner
            .install(container_manifest(), &mut state, &grants)
            .unwrap();
        let installation_id = *first.app().installation_id();
        runner.runtime_provider().fail_next_prepare.set(true);

        let error = runner
            .update(
                container_manifest_at(AppVersion::new(1, 1, 0)),
                &installation_id,
                &mut state,
                &mut grants,
            )
            .unwrap_err();
        assert!(matches!(error, AppOperationRunnerError::RuntimeProvider(_)));
        assert_eq!(
            state
                .installed_apps()
                .get_by_installation_id(&installation_id)
                .unwrap()
                .manifest()
                .version(),
            &AppVersion::new(1, 0, 0)
        );
        assert_eq!(runner.journal().list_incomplete().unwrap().len(), 1);

        let report = runner.recover_incomplete(&mut state, &mut grants).unwrap();

        assert_eq!(report.resumed(), 1);
        assert_eq!(report.committed(), 1);
        assert_eq!(
            state
                .installed_apps()
                .get_by_installation_id(&installation_id)
                .unwrap()
                .manifest()
                .version(),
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
