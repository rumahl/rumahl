use std::error::Error;
use std::fmt;

/// The transport a container HTTP endpoint speaks.
///
/// Only cleartext HTTP is part of the first contract: the OS terminates TLS at
/// the app host, and the container network is a private Docker bridge. HTTPS
/// inside the container needs a separate upstream-verification contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContainerEndpointProtocol {
    Http,
}

impl ContainerEndpointProtocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
        }
    }

    pub fn parse(value: &str) -> Result<Self, ContainerHttpEndpointError> {
        match value {
            "http" => Ok(Self::Http),
            other => Err(ContainerHttpEndpointError::UnsupportedProtocol(
                other.to_owned(),
            )),
        }
    }
}

/// The HTTP surface a container exposes on one of its own ports.
///
/// `path` is the prefix the app serves its UI under (usually `/`), and
/// `health_path` is an optional readiness probe below the same port. Both are
/// absolute, already-normalized URL paths; this type never carries a host,
/// scheme, query or fragment. The host and scheme are decided by the OS proxy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerHttpEndpoint {
    protocol: ContainerEndpointProtocol,
    port: u16,
    path: String,
    health_path: Option<String>,
}

pub const MAX_ENDPOINT_PATH_LENGTH: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContainerHttpEndpointError {
    ZeroPort,
    UnsupportedProtocol(String),
    InvalidPath,
    PathTooLong,
    InvalidHealthPath,
    HealthPathTooLong,
}

impl ContainerHttpEndpoint {
    pub fn new(
        protocol: ContainerEndpointProtocol,
        port: u16,
        path: &str,
        health_path: Option<&str>,
    ) -> Result<Self, ContainerHttpEndpointError> {
        if port == 0 {
            return Err(ContainerHttpEndpointError::ZeroPort);
        }
        // A privileged port is allowed only when the signed manifest gives the
        // service CAP_NET_BIND_SERVICE or keeps the image's own user. The app
        // manifest validator enforces that pairing; this type only checks that
        // the port is non-zero.
        let path = normalize_path(path, ContainerHttpEndpointError::InvalidPath)?;
        let health_path = health_path
            .map(|value| normalize_path(value, ContainerHttpEndpointError::InvalidHealthPath))
            .transpose()
            .map_err(|error| match error {
                ContainerHttpEndpointError::PathTooLong => {
                    ContainerHttpEndpointError::HealthPathTooLong
                }
                other => other,
            })?;
        Ok(Self {
            protocol,
            port,
            path,
            health_path,
        })
    }

    pub fn http(
        port: u16,
        path: &str,
        health_path: Option<&str>,
    ) -> Result<Self, ContainerHttpEndpointError> {
        Self::new(ContainerEndpointProtocol::Http, port, path, health_path)
    }

    pub fn protocol(&self) -> ContainerEndpointProtocol {
        self.protocol
    }

    /// The port inside the container, never a host port.
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn health_path(&self) -> Option<&str> {
        self.health_path.as_deref()
    }
}

fn normalize_path(
    value: &str,
    invalid: ContainerHttpEndpointError,
) -> Result<String, ContainerHttpEndpointError> {
    if value.is_empty() || !value.starts_with('/') {
        return Err(invalid);
    }
    if value.len() > MAX_ENDPOINT_PATH_LENGTH {
        return Err(ContainerHttpEndpointError::PathTooLong);
    }
    if value.len() > 1 && value.ends_with('/') {
        return Err(invalid);
    }
    if value == "/launch"
        || value.starts_with("/launch/")
        || value == "/_rumahl/authorize"
        || value.contains('%')
        || value.contains("//")
        || value
            .split('/')
            .any(|segment| matches!(segment, "." | ".."))
        || !value
            .chars()
            .all(|character| character.is_ascii_graphic() && !matches!(character, '?' | '#' | '\\'))
    {
        return Err(invalid);
    }
    Ok(value.to_owned())
}

impl fmt::Display for ContainerHttpEndpointError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroPort => write!(formatter, "container endpoint port must not be zero"),
            Self::UnsupportedProtocol(protocol) => {
                write!(
                    formatter,
                    "unsupported container endpoint protocol '{protocol}'"
                )
            }
            Self::InvalidPath => write!(formatter, "container endpoint path is invalid"),
            Self::PathTooLong => write!(
                formatter,
                "container endpoint path exceeds {MAX_ENDPOINT_PATH_LENGTH} bytes"
            ),
            Self::InvalidHealthPath => {
                write!(formatter, "container endpoint health path is invalid")
            }
            Self::HealthPathTooLong => write!(
                formatter,
                "container endpoint health path exceeds {MAX_ENDPOINT_PATH_LENGTH} bytes"
            ),
        }
    }
}

impl Error for ContainerHttpEndpointError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_a_normal_absolute_endpoint() {
        let endpoint = ContainerHttpEndpoint::http(8080, "/", Some("/healthz")).unwrap();
        assert_eq!(endpoint.protocol(), ContainerEndpointProtocol::Http);
        assert_eq!(endpoint.port(), 8080);
        assert_eq!(endpoint.path(), "/");
        assert_eq!(endpoint.health_path(), Some("/healthz"));
    }

    #[test]
    fn accepts_a_subpath_without_a_trailing_slash() {
        let endpoint = ContainerHttpEndpoint::http(3000, "/app", Some("/app/health")).unwrap();
        assert_eq!(endpoint.path(), "/app");
        assert_eq!(endpoint.health_path(), Some("/app/health"));
    }

    #[test]
    fn rejects_relative_traversal_and_ambiguous_paths() {
        for value in [
            "",
            "app",
            "//",
            "/app/",
            "//app",
            "/app//ui",
            "/./app",
            "/app/../admin",
            "/a?b",
            "/a#b",
            "/a\\b",
            "/a b",
        ] {
            assert!(
                ContainerHttpEndpoint::http(8080, value, None).is_err(),
                "{value} must be rejected"
            );
        }
    }

    #[test]
    fn rejects_zero_port_and_https_for_now() {
        assert_eq!(
            ContainerHttpEndpoint::http(0, "/", None).unwrap_err(),
            ContainerHttpEndpointError::ZeroPort
        );
        assert!(ContainerHttpEndpoint::http(80, "/", None).is_ok());
        assert!(ContainerHttpEndpoint::http(1024, "/", None).is_ok());
        assert_eq!(
            ContainerEndpointProtocol::parse("https").unwrap_err(),
            ContainerHttpEndpointError::UnsupportedProtocol("https".to_owned())
        );
    }
}
