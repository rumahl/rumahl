use std::error::Error;
use std::sync::Arc;

use crate::{InstallationId, InstalledApp};

/// Live progress for a runtime step: percentage 0..100 plus a short,
/// user-readable status detail. Callbacks are advisory and must never affect
/// operation correctness.
pub type RuntimeProgressReporter = Arc<dyn Fn(u8, &str) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppRuntimeInstallationState {
    Absent,
    Prepared,
    Active,
}

/// Resource use measured by the runtime for one installation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RuntimeUsage {
    pub cpu_percent: f64,
    pub memory_bytes: u64,
}

/// OS boundary for an installation-scoped app runtime.
///
/// Preparation creates the isolated runtime and its secret namespace without
/// starting app code. Activation occurs only after all declared runtime
/// secrets have been delivered. Every operation must be idempotent so an
/// `applying` journal step can be replayed after a process restart.
pub trait AppRuntimeProvider {
    type Error: Error + Send + Sync + 'static;

    /// Prepares the exact runtime declared by `app`, but does not start it.
    /// Replaying the same installation and declaration must succeed; a
    /// conflicting runtime already using the installation identity must fail.
    fn prepare_installation(&self, app: &InstalledApp) -> Result<(), Self::Error>;

    /// Progress-aware preparation. Providers without progress call the normal
    /// preparation path; supervisor-backed providers stream pull/import steps.
    fn prepare_installation_with_progress(
        &self,
        app: &InstalledApp,
        progress: &RuntimeProgressReporter,
    ) -> Result<(), Self::Error> {
        let _ = progress;
        self.prepare_installation(app)
    }

    /// Starts a prepared runtime. Replaying activation of the same runtime is
    /// successful and must not create a second instance.
    fn activate_installation(&self, app: &InstalledApp) -> Result<(), Self::Error>;

    /// Progress-aware activation, used while waiting for an app endpoint.
    fn activate_installation_with_progress(
        &self,
        app: &InstalledApp,
        progress: &RuntimeProgressReporter,
    ) -> Result<(), Self::Error> {
        let _ = progress;
        self.activate_installation(app)
    }

    fn installation_state(
        &self,
        installation_id: &InstallationId,
    ) -> Result<AppRuntimeInstallationState, Self::Error>;

    /// Stops an active runtime while retaining its prepared namespace.
    fn deactivate_installation(
        &self,
        installation_id: &InstallationId,
    ) -> Result<bool, Self::Error>;

    /// Removes a stopped/prepared runtime. An absent runtime is an idempotent
    /// no-op; implementations must reject removal of an active runtime.
    fn remove_installation(&self, installation_id: &InstallationId) -> Result<bool, Self::Error>;

    /// Reads bounded runtime output. Providers without log access fail closed
    /// by returning `None`; container runtimes return an empty page when the
    /// runtime exists but has not emitted output yet.
    fn logs(
        &self,
        _installation_id: &InstallationId,
        _query: &crate::RuntimeLogQuery,
    ) -> Result<Option<crate::RuntimeLogPage>, Self::Error> {
        Ok(None)
    }

    fn usage(
        &self,
        _installation_id: &InstallationId,
    ) -> Result<Option<RuntimeUsage>, Self::Error> {
        Ok(None)
    }

    /// Applies a new per-installation memory limit while the app may be
    /// running. Runtimes without cgroup control keep the default no-op.
    fn update_memory_limit(
        &self,
        _app: &InstalledApp,
        _limit_bytes: u64,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Confirms that a freshly activated runtime is ready for traffic. The
    /// default checks the provider's own installation state; providers with a
    /// deeper probe may override it.
    fn health_check(&self, app: &InstalledApp) -> Result<bool, Self::Error> {
        Ok(self.installation_state(app.installation_id())? == AppRuntimeInstallationState::Active)
    }
}

/// Lets one provider be shared by several adapters (for example one per
/// `RuntimeKind`) without cloning the underlying supervisor client.
impl<P: AppRuntimeProvider> AppRuntimeProvider for Arc<P> {
    type Error = P::Error;

    fn prepare_installation(&self, app: &InstalledApp) -> Result<(), Self::Error> {
        (**self).prepare_installation(app)
    }

    fn prepare_installation_with_progress(
        &self,
        app: &InstalledApp,
        progress: &RuntimeProgressReporter,
    ) -> Result<(), Self::Error> {
        (**self).prepare_installation_with_progress(app, progress)
    }

    fn activate_installation(&self, app: &InstalledApp) -> Result<(), Self::Error> {
        (**self).activate_installation(app)
    }

    fn activate_installation_with_progress(
        &self,
        app: &InstalledApp,
        progress: &RuntimeProgressReporter,
    ) -> Result<(), Self::Error> {
        (**self).activate_installation_with_progress(app, progress)
    }

    fn installation_state(
        &self,
        installation_id: &InstallationId,
    ) -> Result<AppRuntimeInstallationState, Self::Error> {
        (**self).installation_state(installation_id)
    }

    fn deactivate_installation(
        &self,
        installation_id: &InstallationId,
    ) -> Result<bool, Self::Error> {
        (**self).deactivate_installation(installation_id)
    }

    fn remove_installation(&self, installation_id: &InstallationId) -> Result<bool, Self::Error> {
        (**self).remove_installation(installation_id)
    }

    fn logs(
        &self,
        installation_id: &InstallationId,
        query: &crate::RuntimeLogQuery,
    ) -> Result<Option<crate::RuntimeLogPage>, Self::Error> {
        (**self).logs(installation_id, query)
    }

    fn usage(&self, installation_id: &InstallationId) -> Result<Option<RuntimeUsage>, Self::Error> {
        (**self).usage(installation_id)
    }

    fn update_memory_limit(
        &self,
        app: &InstalledApp,
        limit_bytes: u64,
    ) -> Result<(), Self::Error> {
        (**self).update_memory_limit(app, limit_bytes)
    }

    fn health_check(&self, app: &InstalledApp) -> Result<bool, Self::Error> {
        (**self).health_check(app)
    }
}
