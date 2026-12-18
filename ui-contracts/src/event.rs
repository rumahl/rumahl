use serde::{Deserialize, Serialize};

pub const SHELL_EVENT_VERSION: u16 = 1;
pub const MAX_SHELL_EVENT_BYTES: usize = 1024;

/// Server-pushed lifecycle signal. Only the server knows when it really
/// restarts or powers off, so clients must never guess this from timeouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SystemState {
    Restarting,
    ShuttingDown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ShellEvent {
    SnapshotChanged {
        #[serde(rename = "eventVersion")]
        event_version: u16,
        revision: String,
    },
    SessionRevoked {
        #[serde(rename = "eventVersion")]
        event_version: u16,
    },
    SystemLifecycle {
        #[serde(rename = "eventVersion")]
        event_version: u16,
        state: SystemState,
    },
    /// The OS-owned active-warning set changed. Clients reload the warning API.
    WarningsChanged {
        #[serde(rename = "eventVersion")]
        event_version: u16,
    },
    /// One long-running app action advanced. This is the authoritative state
    /// of install, update, uninstall, start and stop operations.
    AppOperation {
        #[serde(rename = "eventVersion")]
        event_version: u16,
        #[serde(rename = "operationId")]
        operation_id: String,
        #[serde(rename = "appId", skip_serializing_if = "Option::is_none")]
        app_id: Option<String>,
        action: String,
        state: String,
        stage: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        progress: Option<u8>,
        #[serde(skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        #[serde(rename = "errorCode", skip_serializing_if = "Option::is_none")]
        error_code: Option<String>,
        #[serde(rename = "errorDetail", skip_serializing_if = "Option::is_none")]
        error_detail: Option<String>,
    },
    /// At least one installed app runtime changed state; clients reload the
    /// live app status list instead of polling the OS themselves.
    AppStatusChanged {
        #[serde(rename = "eventVersion")]
        event_version: u16,
    },
    /// The installed-app catalog changed; clients reload it immediately.
    AppCatalogChanged {
        #[serde(rename = "eventVersion")]
        event_version: u16,
    },
    /// Any user-visible platform state changed; clients reload the snapshot
    /// instead of waiting for a polling timer.
    StateChanged {
        #[serde(rename = "eventVersion")]
        event_version: u16,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellEventError {
    Invalid,
    TooLarge,
}

impl ShellEvent {
    pub fn snapshot_changed(revision: impl Into<String>) -> Result<Self, ShellEventError> {
        let revision = revision.into();
        if !valid_revision(&revision) {
            return Err(ShellEventError::Invalid);
        }
        Ok(Self::SnapshotChanged {
            event_version: SHELL_EVENT_VERSION,
            revision,
        })
    }

    pub fn session_revoked() -> Self {
        Self::SessionRevoked {
            event_version: SHELL_EVENT_VERSION,
        }
    }

    pub fn system_lifecycle(state: SystemState) -> Self {
        Self::SystemLifecycle {
            event_version: SHELL_EVENT_VERSION,
            state,
        }
    }

    pub fn warnings_changed() -> Self {
        Self::WarningsChanged {
            event_version: SHELL_EVENT_VERSION,
        }
    }

    pub fn app_status_changed() -> Self {
        Self::AppStatusChanged {
            event_version: SHELL_EVENT_VERSION,
        }
    }

    pub fn app_catalog_changed() -> Self {
        Self::AppCatalogChanged {
            event_version: SHELL_EVENT_VERSION,
        }
    }

    pub fn state_changed() -> Self {
        Self::StateChanged {
            event_version: SHELL_EVENT_VERSION,
        }
    }

    /// Builds a bounded operation progress event. Returns `Invalid` if any
    /// field would exceed its wire budget instead of leaking oversized text.
    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    pub fn app_operation(
        operation_id: &str,
        app_id: Option<&str>,
        action: &str,
        state: &str,
        stage: &str,
        progress: Option<u8>,
        detail: Option<&str>,
        error_code: Option<&str>,
        error_detail: Option<&str>,
    ) -> Result<Self, ShellEventError> {
        if !valid_token(operation_id)
            || !valid_token(action)
            || !valid_token(state)
            || !valid_token(stage)
            || app_id.is_some_and(|value| !valid_app_id(value))
            || progress.is_some_and(|value| value > 100)
            || detail.is_some_and(|value| {
                value.len() > 200 || value.chars().any(char::is_control)
            })
            || error_code.is_some_and(|value| !valid_token(value))
            || error_detail.is_some_and(|value| {
                value.len() > 300 || value.chars().any(char::is_control)
            })
        {
            return Err(ShellEventError::Invalid);
        }
        Ok(Self::AppOperation {
            event_version: SHELL_EVENT_VERSION,
            operation_id: operation_id.to_owned(),
            app_id: app_id.map(str::to_owned),
            action: action.to_owned(),
            state: state.to_owned(),
            stage: stage.to_owned(),
            progress,
            detail: detail.map(str::to_owned),
            error_code: error_code.map(str::to_owned),
            error_detail: error_detail.map(str::to_owned),
        })
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, ShellEventError> {
        if bytes.len() > MAX_SHELL_EVENT_BYTES {
            return Err(ShellEventError::TooLarge);
        }
        let event: Self = serde_json::from_slice(bytes).map_err(|_| ShellEventError::Invalid)?;
        match &event {
            Self::SnapshotChanged {
                event_version,
                revision,
            } if *event_version == SHELL_EVENT_VERSION && valid_revision(revision) => Ok(event),
            Self::SessionRevoked { event_version } if *event_version == SHELL_EVENT_VERSION => {
                Ok(event)
            }
            Self::SystemLifecycle { event_version, .. }
                if *event_version == SHELL_EVENT_VERSION =>
            {
                Ok(event)
            }
            Self::WarningsChanged { event_version } if *event_version == SHELL_EVENT_VERSION => {
                Ok(event)
            }
            Self::AppStatusChanged { event_version } if *event_version == SHELL_EVENT_VERSION => {
                Ok(event)
            }
            Self::AppCatalogChanged { event_version } if *event_version == SHELL_EVENT_VERSION => {
                Ok(event)
            }
            Self::StateChanged { event_version } if *event_version == SHELL_EVENT_VERSION => {
                Ok(event)
            }
            Self::AppOperation {
                event_version,
                operation_id,
                app_id,
                action,
                state,
                stage,
                progress,
                detail,
                error_code,
                error_detail,
            } if *event_version == SHELL_EVENT_VERSION
                && valid_token(operation_id)
                && valid_token(action)
                && valid_token(state)
                && valid_token(stage)
                && app_id.as_deref().is_none_or(valid_app_id)
                && progress.is_none_or(|value| value <= 100)
                && detail.as_deref().is_none_or(|value| {
                    value.len() <= 200 && !value.chars().any(char::is_control)
                })
                && error_code.as_deref().is_none_or(valid_token)
                && error_detail.as_deref().is_none_or(|value| {
                    value.len() <= 300 && !value.chars().any(char::is_control)
                }) =>
            {
                Ok(event)
            }
            _ => Err(ShellEventError::Invalid),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("ShellEvent has only serializable fields")
    }
}

fn valid_revision(revision: &str) -> bool {
    !revision.is_empty()
        && revision.len() <= 128
        && revision
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn valid_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn valid_app_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_bounded_revision_signal() {
        let event = ShellEvent::snapshot_changed("revision-42").unwrap();
        assert_eq!(ShellEvent::parse(event.to_json().as_bytes()), Ok(event));
        let event = ShellEvent::warnings_changed();
        assert_eq!(ShellEvent::parse(event.to_json().as_bytes()), Ok(event));
    }

    #[test]
    fn refuses_unknown_fields_versions_and_oversized_events() {
        for payload in [
            r#"{"kind":"snapshot_changed","eventVersion":2,"revision":"r"}"#,
            r#"{"kind":"snapshot_changed","eventVersion":1,"revision":"../private"}"#,
            r#"{"kind":"session_revoked","eventVersion":1,"secret":"x"}"#,
        ] {
            assert_eq!(
                ShellEvent::parse(payload.as_bytes()),
                Err(ShellEventError::Invalid)
            );
        }
        assert_eq!(
            ShellEvent::parse(&vec![b'x'; MAX_SHELL_EVENT_BYTES + 1]),
            Err(ShellEventError::TooLarge)
        );
    }
}
