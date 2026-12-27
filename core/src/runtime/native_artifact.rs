use std::error::Error;
use std::fmt;

use super::PackagePath;

/// Max characters in a target ABI identifier (a Rust-style target triple).
pub const MAX_NATIVE_ABI_LENGTH: usize = 64;

/// The signed payload of a native app: one executable and the ABI it was
/// built for. No execution path exists yet; this contract lets packages be
/// built, signed, verified and described before a sandbox is available.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeArtifact {
    path: PackagePath,
    abi: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeArtifactError {
    EmptyAbi,
    AbiTooLong,
    InvalidAbi,
}

/// Target triple compiled into this host build, used only for older signed
/// packages that predate the explicit `abi` field.
pub fn host_native_abi() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x86_64-unknown-linux-gnu",
        "aarch64" => "aarch64-unknown-linux-gnu",
        "arm" => "arm-unknown-linux-gnueabihf",
        "x86" => "i686-unknown-linux-gnu",
        "riscv64" => "riscv64-unknown-linux-gnu",
        "powerpc64" => "powerpc64-unknown-linux-gnu",
        "s390x" => "s390x-unknown-linux-gnu",
        _ => "unknown-unknown-linux-gnu",
    }
}

impl NativeArtifact {
    pub fn new(path: PackagePath, abi: impl Into<String>) -> Result<Self, NativeArtifactError> {
        let abi = abi.into();
        if abi.is_empty() {
            return Err(NativeArtifactError::EmptyAbi);
        }
        if abi.len() > MAX_NATIVE_ABI_LENGTH {
            return Err(NativeArtifactError::AbiTooLong);
        }
        if !abi.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_' | b'.')
        }) || abi.starts_with('-')
            || abi.ends_with('-')
            || !abi.contains('-')
        {
            return Err(NativeArtifactError::InvalidAbi);
        }
        Ok(Self { path, abi })
    }

    pub fn path(&self) -> &PackagePath {
        &self.path
    }

    /// The target ABI, for example `x86_64-unknown-linux-gnu`.
    pub fn abi(&self) -> &str {
        &self.abi
    }
}

impl From<PackagePath> for NativeArtifact {
    fn from(path: PackagePath) -> Self {
        Self {
            path,
            abi: host_native_abi().to_owned(),
        }
    }
}

impl fmt::Display for NativeArtifactError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyAbi => write!(formatter, "native artifact ABI must not be empty"),
            Self::AbiTooLong => write!(
                formatter,
                "native artifact ABI exceeds {MAX_NATIVE_ABI_LENGTH} bytes"
            ),
            Self::InvalidAbi => write!(
                formatter,
                "native artifact ABI must be a lowercase target triple"
            ),
        }
    }
}

impl Error for NativeArtifactError {}

/// Whether a signed native target triple can run on this host. The runtime
/// only executes Linux binaries for the machine's own architecture; the full
/// triple stays in the manifest so a package remains self-describing.
pub fn native_abi_matches_host(abi: &str) -> bool {
    let architecture = std::env::consts::ARCH;
    let prefix = match architecture {
        "x86_64" => "x86_64-",
        "aarch64" => "aarch64-",
        "arm" => "arm",
        "x86" => "i686-",
        "riscv64" => "riscv64-",
        "powerpc64" => "powerpc64",
        "s390x" => "s390x-",
        _ => return false,
    };
    abi.starts_with(prefix) && abi.contains("-linux-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_target_triples_and_rejects_free_form_strings() {
        let path = PackagePath::parse("runtime/app").unwrap();
        for abi in [
            "x86_64-unknown-linux-gnu",
            "aarch64-unknown-linux-musl",
            "x86_64-unknown-linux-gnu.2",
        ] {
            assert!(NativeArtifact::new(path.clone(), abi).is_ok(), "{abi}");
        }
        for abi in [
            "",
            "x86_64",
            "X86_64-unknown-linux",
            "-gnu",
            "gnu-",
            "a b-linux",
        ] {
            assert!(NativeArtifact::new(path.clone(), abi).is_err(), "{abi}");
        }
    }
}
