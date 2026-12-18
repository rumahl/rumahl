//! Dispatch runtime-control requests to the container or native target.
//!
//! The supervisor owns one control socket. Both targets are selected by the
//! signed runtime kind for prepare/activate; lifecycle calls after a restart
//! are routed by installation ownership so native artifacts are never sent to
//! the Docker target (and vice versa).

use std::error::Error;
use std::fmt;

use rumahl_core::{
    InstallationId, RuntimeKind, RuntimeLogPage, RuntimeLogQuery, RuntimeProgressReporter,
};

use crate::{
    RuntimeControlTarget, RuntimeControlTargetOutcome, RuntimeEndpointAddress,
    RuntimeInstallationSpec,
};
use crate::runtime_provider::RuntimeControlErrorDetails;

pub struct RuntimeTargetRouter<D, N> {
    docker: D,
    native: N,
}

#[derive(Debug)]
pub enum RuntimeTargetRouterError<D, N> {
    Docker(D),
    Native(N),
}

impl<D, N> RuntimeTargetRouter<D, N> {
    pub fn new(docker: D, native: N) -> Self {
        Self { docker, native }
    }

    pub fn docker(&self) -> &D {
        &self.docker
    }

    pub fn native(&self) -> &N {
        &self.native
    }
}

impl<D, N> RuntimeControlTarget for RuntimeTargetRouter<D, N>
where
    D: RuntimeControlTarget,
    N: RuntimeControlTarget,
{
    type Error = RuntimeTargetRouterError<D::Error, N::Error>;

    fn prepare(
        &self,
        spec: RuntimeInstallationSpec,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        match spec.runtime().kind() {
            RuntimeKind::Native => self
                .native
                .prepare(spec)
                .map_err(RuntimeTargetRouterError::Native),
            RuntimeKind::Web | RuntimeKind::Container | RuntimeKind::Upstream => self
                .docker
                .prepare(spec)
                .map_err(RuntimeTargetRouterError::Docker),
        }
    }

    fn prepare_with_progress(
        &self,
        spec: RuntimeInstallationSpec,
        progress: &RuntimeProgressReporter,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        match spec.runtime().kind() {
            RuntimeKind::Native => self
                .native
                .prepare_with_progress(spec, progress)
                .map_err(RuntimeTargetRouterError::Native),
            RuntimeKind::Web | RuntimeKind::Container | RuntimeKind::Upstream => self
                .docker
                .prepare_with_progress(spec, progress)
                .map_err(RuntimeTargetRouterError::Docker),
        }
    }

    fn activate(
        &self,
        spec: RuntimeInstallationSpec,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        match spec.runtime().kind() {
            RuntimeKind::Native => self
                .native
                .activate(spec)
                .map_err(RuntimeTargetRouterError::Native),
            RuntimeKind::Web | RuntimeKind::Container | RuntimeKind::Upstream => self
                .docker
                .activate(spec)
                .map_err(RuntimeTargetRouterError::Docker),
        }
    }

    fn activate_with_progress(
        &self,
        spec: RuntimeInstallationSpec,
        progress: &RuntimeProgressReporter,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        match spec.runtime().kind() {
            RuntimeKind::Native => self
                .native
                .activate_with_progress(spec, progress)
                .map_err(RuntimeTargetRouterError::Native),
            RuntimeKind::Web | RuntimeKind::Container | RuntimeKind::Upstream => self
                .docker
                .activate_with_progress(spec, progress)
                .map_err(RuntimeTargetRouterError::Docker),
        }
    }

    fn installation_state(
        &self,
        installation_id: InstallationId,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        match self.target(installation_id) {
            Target::Native => self
                .native
                .installation_state(installation_id)
                .map_err(RuntimeTargetRouterError::Native),
            Target::Docker => self
                .docker
                .installation_state(installation_id)
                .map_err(RuntimeTargetRouterError::Docker),
        }
    }

    fn deactivate(
        &self,
        installation_id: InstallationId,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        match self.target(installation_id) {
            Target::Native => self
                .native
                .deactivate(installation_id)
                .map_err(RuntimeTargetRouterError::Native),
            Target::Docker => self
                .docker
                .deactivate(installation_id)
                .map_err(RuntimeTargetRouterError::Docker),
        }
    }

    fn remove(
        &self,
        installation_id: InstallationId,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        match self.target(installation_id) {
            Target::Native => self
                .native
                .remove(installation_id)
                .map_err(RuntimeTargetRouterError::Native),
            Target::Docker => self
                .docker
                .remove(installation_id)
                .map_err(RuntimeTargetRouterError::Docker),
        }
    }

    fn endpoint(
        &self,
        installation_id: InstallationId,
    ) -> Result<Option<RuntimeEndpointAddress>, Self::Error> {
        self.docker
            .endpoint(installation_id)
            .map_err(RuntimeTargetRouterError::Docker)
    }

    fn usage(
        &self,
        installation_id: InstallationId,
    ) -> Result<Option<rumahl_core::RuntimeUsage>, Self::Error> {
        match self.target(installation_id) {
            Target::Native => self
                .native
                .usage(installation_id)
                .map_err(RuntimeTargetRouterError::Native),
            Target::Docker => self
                .docker
                .usage(installation_id)
                .map_err(RuntimeTargetRouterError::Docker),
        }
    }

    fn logs(
        &self,
        installation_id: InstallationId,
        query: RuntimeLogQuery,
    ) -> Result<Option<RuntimeLogPage>, Self::Error> {
        match self.target(installation_id) {
            Target::Native => self
                .native
                .logs(installation_id, query)
                .map_err(RuntimeTargetRouterError::Native),
            Target::Docker => self
                .docker
                .logs(installation_id, query)
                .map_err(RuntimeTargetRouterError::Docker),
        }
    }

    fn owns_installation(&self, installation_id: InstallationId) -> bool {
        self.target(installation_id) == Target::Native
            || self.docker.owns_installation(installation_id)
    }

    fn error_details(&self, error: &Self::Error) -> RuntimeControlErrorDetails {
        match error {
            RuntimeTargetRouterError::Docker(cause) => self.docker.error_details(cause),
            RuntimeTargetRouterError::Native(cause) => self.native.error_details(cause),
        }
    }
}

impl<D, N> RuntimeTargetRouter<D, N>
where
    D: RuntimeControlTarget,
    N: RuntimeControlTarget,
{
    fn target(&self, installation_id: InstallationId) -> Target {
        if self.native.owns_installation(installation_id) {
            Target::Native
        } else {
            Target::Docker
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Docker,
    Native,
}

impl<D, N> fmt::Display for RuntimeTargetRouterError<D, N>
where
    D: fmt::Display,
    N: fmt::Display,
{
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Docker(error) => error.fmt(formatter),
            Self::Native(error) => error.fmt(formatter),
        }
    }
}

impl<D, N> Error for RuntimeTargetRouterError<D, N>
where
    D: Error + 'static,
    N: Error + 'static,
{
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Docker(error) => Some(error),
            Self::Native(error) => Some(error),
        }
    }
}
