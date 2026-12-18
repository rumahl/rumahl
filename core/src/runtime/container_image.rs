use std::error::Error;
use std::fmt;

/// An immutable registry reference to a container image.
///
/// The reference must carry a `sha256:` digest; tags are deliberately
/// rejected. A registry may serve a different platform for the same
/// multi-architecture index, but the content behind the digest cannot change.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ContainerImageReference(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerImageReferenceError {
    Empty,
    TooLong,
    MissingDigest,
    MutableReference,
    InvalidDigest,
    InvalidCharacter,
    InvalidName,
    LocalRegistry,
}

impl ContainerImageReference {
    pub const MAX_LENGTH: usize = 512;

    pub fn parse(value: impl Into<String>) -> Result<Self, ContainerImageReferenceError> {
        let value = value.into();
        if value.is_empty() {
            return Err(ContainerImageReferenceError::Empty);
        }
        if value.len() > Self::MAX_LENGTH {
            return Err(ContainerImageReferenceError::TooLong);
        }
        if value.bytes().any(|byte| {
            !byte.is_ascii_alphanumeric()
                && !matches!(byte, b'.' | b'_' | b'-' | b'/' | b':' | b'@')
        }) {
            return Err(ContainerImageReferenceError::InvalidCharacter);
        }

        let (name, digest) = value
            .rsplit_once("@sha256:")
            .ok_or(ContainerImageReferenceError::MissingDigest)?;
        if name.is_empty() || name.contains('@') || name.contains(":") && !has_registry_port(name) {
            return Err(ContainerImageReferenceError::MutableReference);
        }
        if name.contains("..")
            || name.starts_with('/')
            || name.ends_with('/')
            || name
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return Err(ContainerImageReferenceError::InvalidName);
        }
        let first = name
            .split('/')
            .next()
            .ok_or(ContainerImageReferenceError::InvalidName)?;
        let registry = if first.contains('.') || first.contains(':') || first == "localhost" {
            Some(first)
        } else {
            None
        };
        if let Some(registry) = registry {
            let host = registry
                .split(':')
                .next()
                .ok_or(ContainerImageReferenceError::InvalidName)?;
            let host = host.trim_matches(['[', ']']);
            if host == "localhost"
                || host == "0.0.0.0"
                || host == "::1"
                || host.starts_with("127.")
                || host.starts_with("169.254.")
                || host.ends_with(".local")
            {
                return Err(ContainerImageReferenceError::LocalRegistry);
            }
        }
        if digest.len() != 64
            || !digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        {
            return Err(ContainerImageReferenceError::InvalidDigest);
        }

        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn has_registry_port(name: &str) -> bool {
    name.split('/')
        .next()
        .and_then(|first| first.rsplit_once(':'))
        .is_some_and(|(_, port)| !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()))
}

impl fmt::Display for ContainerImageReference {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl AsRef<str> for ContainerImageReference {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for ContainerImageReferenceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(formatter, "container image reference must not be empty"),
            Self::TooLong => write!(
                formatter,
                "container image reference exceeds {} bytes",
                ContainerImageReference::MAX_LENGTH
            ),
            Self::MissingDigest => write!(
                formatter,
                "container image reference must include an @sha256: digest"
            ),
            Self::MutableReference => write!(
                formatter,
                "container image reference must not carry a tag or mutable name"
            ),
            Self::InvalidDigest => {
                write!(
                    formatter,
                    "container image digest must be 64 lowercase hex characters"
                )
            }
            Self::InvalidCharacter => {
                write!(
                    formatter,
                    "container image reference contains an invalid character"
                )
            }
            Self::InvalidName => write!(formatter, "container image name is invalid"),
            Self::LocalRegistry => write!(
                formatter,
                "container image reference must not point at a loopback or link-local registry"
            ),
        }
    }
}

impl Error for ContainerImageReferenceError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_digest_pinned_images() {
        let image = ContainerImageReference::parse(format!(
            "ghcr.io/rumahl/home-assistant@sha256:{}",
            "a".repeat(64)
        ))
        .unwrap();
        assert!(image.as_str().starts_with("ghcr.io/"));

        let docker_hub = ContainerImageReference::parse(format!(
            "docker.io/library/nextcloud@sha256:{}",
            "0".repeat(64)
        ))
        .unwrap();
        assert!(docker_hub.as_str().starts_with("docker.io/"));
    }

    #[test]
    fn rejects_tags_and_short_digests() {
        assert_eq!(
            ContainerImageReference::parse("ghcr.io/rumahl/app:latest").unwrap_err(),
            ContainerImageReferenceError::MissingDigest
        );
        assert_eq!(
            ContainerImageReference::parse(format!("ghcr.io/rumahl/app@sha256:{}", "A".repeat(64)))
                .unwrap_err(),
            ContainerImageReferenceError::InvalidDigest
        );
        assert_eq!(
            ContainerImageReference::parse("ghcr.io/rumahl/app@sha256:abcd").unwrap_err(),
            ContainerImageReferenceError::InvalidDigest
        );
    }

    #[test]
    fn rejects_local_and_malformed_registries() {
        assert_eq!(
            ContainerImageReference::parse(format!("localhost/app@sha256:{}", "a".repeat(64)))
                .unwrap_err(),
            ContainerImageReferenceError::LocalRegistry
        );
        assert_eq!(
            ContainerImageReference::parse(format!("127.0.0.1/app@sha256:{}", "a".repeat(64)))
                .unwrap_err(),
            ContainerImageReferenceError::LocalRegistry
        );
        assert_eq!(
            ContainerImageReference::parse(format!("ghcr.io//app@sha256:{}", "a".repeat(64)))
                .unwrap_err(),
            ContainerImageReferenceError::InvalidName
        );
    }

    #[test]
    fn accepts_a_registry_port() {
        let image = ContainerImageReference::parse(format!(
            "registry.example.com:5000/app@sha256:{}",
            "a".repeat(64)
        ))
        .unwrap();
        assert!(image.as_str().contains(":5000/"));
    }
}
