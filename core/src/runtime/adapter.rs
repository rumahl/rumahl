use std::error::Error;
use std::fmt;

use crate::{CapabilityExecution, EventDelivery, InstalledApp, OperationContext};

use super::{
    RuntimeCapabilityResult, RuntimeKind, RuntimeLogPage, RuntimeLogQuery,
    RuntimeProgressReporter, RuntimeStatus,
};

pub trait RuntimeAdapter: Send + Sync {
    fn kind(&self) -> RuntimeKind;

    fn start(
        &self,
        context: &OperationContext,
        app: &InstalledApp,
    ) -> Result<RuntimeStatus, RuntimeAdapterError>;

    /// Starts an app while streaming real progress percentages and details.
    /// Adapters that cannot report step progress fall back to `start`.
    fn start_with_progress(
        &self,
        context: &OperationContext,
        app: &InstalledApp,
        progress: &RuntimeProgressReporter,
    ) -> Result<RuntimeStatus, RuntimeAdapterError> {
        let _ = progress;
        self.start(context, app)
    }

    fn stop(
        &self,
        context: &OperationContext,
        app: &InstalledApp,
    ) -> Result<RuntimeStatus, RuntimeAdapterError>;

    fn status(
        &self,
        context: &OperationContext,
        app: &InstalledApp,
    ) -> Result<RuntimeStatus, RuntimeAdapterError>;

    fn execute_capability(
        &self,
        app: &InstalledApp,
        execution: &CapabilityExecution,
    ) -> Result<RuntimeCapabilityResult, RuntimeAdapterError>;

    fn deliver_event(
        &self,
        app: &InstalledApp,
        delivery: &EventDelivery,
    ) -> Result<(), RuntimeAdapterError>;

    fn usage(
        &self,
        _app: &InstalledApp,
    ) -> Result<Option<crate::RuntimeUsage>, RuntimeAdapterError> {
        Ok(None)
    }

    /// Applies a new per-app memory limit through the runtime's cgroup
    /// controls. Adapters whose runtime has no cgroup support reject it.
    fn update_memory_limit(
        &self,
        _context: &OperationContext,
        _app: &InstalledApp,
        _limit_bytes: u64,
    ) -> Result<(), RuntimeAdapterError> {
        Err(RuntimeAdapterError::Unavailable)
    }

    /// Bounded runtime log access. Stateless/web adapters keep the default
    /// fail-closed response; container adapters read engine output.
    fn logs(
        &self,
        _context: &OperationContext,
        _app: &InstalledApp,
        _query: &RuntimeLogQuery,
    ) -> Result<RuntimeLogPage, RuntimeAdapterError> {
        Err(RuntimeAdapterError::Unavailable)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeAdapterError {
    Unavailable,
    Rejected,
    Failed,
    /// The adapter failed with a bounded, user-safe cause from the runtime
    /// supervisor so the shell can explain what went wrong.
    FailedWithDetail(String),
}

impl fmt::Display for RuntimeAdapterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => {
                write!(f, "runtime adapter is unavailable")
            }

            Self::Rejected => {
                write!(f, "runtime adapter rejected the operation")
            }

            Self::Failed => {
                write!(f, "runtime adapter failed to complete the operation")
            }
            Self::FailedWithDetail(detail) => write!(f, "runtime adapter failed: {detail}"),
        }
    }
}

impl Error for RuntimeAdapterError {}
