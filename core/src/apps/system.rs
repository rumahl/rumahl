use std::error::Error;
use std::fmt;

use crate::{CapabilityId, PublisherId};

use super::STREAMING_ENGINE_CAPABILITY;

/// Only rumahl-owned publisher identities may sign a system package. A normal
/// third-party app can provide ordinary capabilities, never a system service.
pub fn is_system_publisher(publisher: &PublisherId) -> bool {
    publisher.as_str() == "com.rumahl" || publisher.as_str().starts_with("com.rumahl.")
}

/// Capabilities that belong to the OS itself. They are reserved for packages
/// that declare a system kind and are verified with the system trust store.
pub const RESERVED_SYSTEM_CAPABILITIES: &[&str] = &[STREAMING_ENGINE_CAPABILITY];

pub fn is_reserved_system_capability(capability: &CapabilityId) -> bool {
    RESERVED_SYSTEM_CAPABILITIES.contains(&capability.as_str())
}

/// The official Store entry that provides a reserved system capability. The
/// installer uses this to offer "Install & Continue" for a missing component.
pub fn system_component_for_capability(capability: &CapabilityId) -> Option<&'static str> {
    match capability.as_str() {
        STREAMING_ENGINE_CAPABILITY => Some("com.rumahl.streaming"),
        _ => None,
    }
}

/// A system app is a first-class Store entry that may open a window. A system
/// service is background-only and always on. Both are installed once per
/// device and may use the native runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemAppKind {
    App,
    Service,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemAppKindParseError {
    Unknown,
}

impl SystemAppKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Service => "service",
        }
    }

    pub fn parse(value: &str) -> Result<Self, SystemAppKindParseError> {
        match value {
            "app" => Ok(Self::App),
            "service" => Ok(Self::Service),
            _ => Err(SystemAppKindParseError::Unknown),
        }
    }
}

impl fmt::Display for SystemAppKindParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("system kind must be 'app' or 'service'")
    }
}

impl Error for SystemAppKindParseError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_two_system_kinds_and_rejects_unknown_values() {
        assert_eq!(SystemAppKind::parse("app").unwrap(), SystemAppKind::App);
        assert_eq!(
            SystemAppKind::parse("service").unwrap(),
            SystemAppKind::Service
        );
        assert_eq!(
            SystemAppKind::parse("daemon"),
            Err(SystemAppKindParseError::Unknown)
        );
        assert_eq!(SystemAppKind::App.as_str(), "app");
        assert_eq!(SystemAppKind::Service.as_str(), "service");
    }

    #[test]
    fn only_rumahl_publishers_are_system_publishers() {
        assert!(is_system_publisher(
            &PublisherId::parse("com.rumahl").unwrap()
        ));
        assert!(is_system_publisher(
            &PublisherId::parse("com.rumahl.streaming").unwrap()
        ));
        assert!(!is_system_publisher(
            &PublisherId::parse("com.example").unwrap()
        ));
        assert!(!is_system_publisher(
            &PublisherId::parse("org.rumahl").unwrap()
        ));
    }

    #[test]
    fn the_streaming_engine_capability_is_reserved() {
        assert!(is_reserved_system_capability(
            &CapabilityId::parse(STREAMING_ENGINE_CAPABILITY).unwrap()
        ));
        assert!(!is_reserved_system_capability(
            &CapabilityId::parse("com.example.ordinary").unwrap()
        ));
    }
}
