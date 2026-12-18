//! Bounded runtime log queries and normalized log lines.
//!
//! The platform service asks the installation-scoped runtime for recent or
//! incremental output. Implementations return timestamped records; callers
//! must not assume any particular container engine on the wire.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeLogQuery {
    /// Maximum number of recent records to return per container.
    pub tail: u16,
    /// Only records newer than this timestamp (RFC 3339 / Unix timestamp).
    pub since: Option<String>,
    /// Only records older than this timestamp.
    pub until: Option<String>,
}

impl RuntimeLogQuery {
    pub fn tail(tail: u16) -> Self {
        Self {
            tail,
            since: None,
            until: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeLogLine {
    /// Engine timestamp, usually RFC 3339 with nanoseconds.
    pub timestamp: String,
    /// `stdout` or `stderr`.
    pub stream: String,
    /// Runtime service identifier (for single-container apps this is `main`).
    pub service: String,
    /// Human-readable message with engine framing removed.
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuntimeLogPage {
    pub lines: Vec<RuntimeLogLine>,
    /// True when older or excess output was omitted by the bounded response.
    pub truncated: bool,
}
