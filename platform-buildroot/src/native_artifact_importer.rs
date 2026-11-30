//! Supervisor-side staging of signed native executables.
//!
//! Native artifacts cross the same trust boundary as container images: the
//! platform service verifies the package, but only the runtime supervisor may
//! place an executable where the sandbox can run it. Staging is content
//! addressed, verifies the signed SHA-256 and keeps no writable path inside the
//! artifact directory.

use std::error::Error;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rumahl_core::{InstallationId, NativeArtifact};
use sha2::{Digest, Sha256};

/// Upper bound for one native executable accepted from a package.
pub const MAX_NATIVE_ARTIFACT_BYTES: u64 = 256 * 1024 * 1024;
const ARTIFACT_FILE_PREFIX: &str = "artifact-";
const METADATA_FILE: &str = "artifact.json";
const MAX_METADATA_BYTES: u64 = 16 * 1024;
const DIRECTORY_MODE: u32 = 0o700;
const ARTIFACT_MODE: u32 = 0o700;
const METADATA_MODE: u32 = 0o600;
const SHA256_HEX_LENGTH: usize = 64;

/// One staged native executable and the metadata that binds it to a signed
/// package file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedNativeArtifact {
    path: PathBuf,
    sha256: String,
    abi: String,
    bytes: u64,
}

impl StagedNativeArtifact {
    /// Builds the metadata result for a staged artifact. Platform-side clients
    /// use the package path; the supervisor uses the content-addressed path it
    /// wrote.
    pub fn new(
        path: impl Into<PathBuf>,
        sha256: impl Into<String>,
        abi: impl Into<String>,
        bytes: u64,
    ) -> Self {
        Self {
            path: path.into(),
            sha256: sha256.into(),
            abi: abi.into(),
            bytes,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    pub fn abi(&self) -> &str {
        &self.abi
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }
}

/// Stages a signed native executable for one installation. The platform-side
/// implementation sends the bytes over the runtime artifact socket.
pub trait NativeArtifactImporter {
    type Error: Error + Send + Sync + 'static;

    fn stage_artifact(
        &self,
        installation_id: &InstallationId,
        package_root: &Path,
        artifact: &NativeArtifact,
    ) -> Result<StagedNativeArtifact, Self::Error>;
}

/// Fail-closed importer used by platforms that only configure container
/// artifacts (and by tests that do not exercise native packages).
#[derive(Debug, Clone, Copy, Default)]
pub struct UnavailableNativeArtifactImporter;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeArtifactUnavailable;

impl NativeArtifactImporter for UnavailableNativeArtifactImporter {
    type Error = NativeArtifactUnavailable;

    fn stage_artifact(
        &self,
        _installation_id: &InstallationId,
        _package_root: &Path,
        _artifact: &NativeArtifact,
    ) -> Result<StagedNativeArtifact, Self::Error> {
        Err(NativeArtifactUnavailable)
    }
}

/// Supervisor-side target that owns where native executables may live.
pub trait NativeArtifactTarget {
    type Error: Error + Send + Sync + 'static;

    fn stage_artifact(
        &self,
        installation_id: &InstallationId,
        artifact_path: &str,
        abi: &str,
        sha256: &str,
        bytes: &[u8],
    ) -> Result<StagedNativeArtifact, Self::Error>;
}

#[derive(Debug, Clone)]
pub struct NativeArtifactStoreConfig {
    root: PathBuf,
    max_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeArtifactStoreConfigError {
    RootMustBeAbsolute,
    InvalidMaxBytes,
}

#[derive(Debug, Clone)]
pub struct NativeArtifactStore {
    config: NativeArtifactStoreConfig,
}

#[derive(Debug)]
pub enum NativeArtifactStoreError {
    Root(io::Error),
    RootIsNotDirectory,
    RootOwnerMismatch { expected: u32, actual: u32 },
    RootPermissions(u32),
    InvalidArtifactPath,
    InvalidAbi,
    InvalidDigest,
    BytesTooLarge,
    DigestMismatch,
    Directory(io::Error),
    DirectoryIsNotDirectory,
    DirectoryOwnerMismatch { expected: u32, actual: u32 },
    DirectoryPermissions(u32),
    File(io::Error),
    FileIsNotRegular,
    FileTooLarge,
    Metadata(io::Error),
    MetadataTooLarge,
    MetadataMalformed,
    ArtifactFileIsNotRegular,
    ArtifactFileSymlink,
}

#[derive(Debug)]
pub enum NativeArtifactReadError {
    Missing,
    Metadata(io::Error),
    MetadataTooLarge,
    MetadataMalformed,
    FileIsNotRegular,
    FileSymlink,
    TooLarge,
}

impl NativeArtifactStoreConfig {
    pub fn new(
        root: impl Into<PathBuf>,
        max_bytes: u64,
    ) -> Result<Self, NativeArtifactStoreConfigError> {
        let root = root.into();
        if !root.is_absolute() {
            return Err(NativeArtifactStoreConfigError::RootMustBeAbsolute);
        }
        if max_bytes == 0 || max_bytes > MAX_NATIVE_ARTIFACT_BYTES {
            return Err(NativeArtifactStoreConfigError::InvalidMaxBytes);
        }
        Ok(Self { root, max_bytes })
    }

    pub fn with_default_limit(
        root: impl Into<PathBuf>,
    ) -> Result<Self, NativeArtifactStoreConfigError> {
        Self::new(root, MAX_NATIVE_ARTIFACT_BYTES)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn max_bytes(&self) -> u64 {
        self.max_bytes
    }
}

impl NativeArtifactStore {
    pub fn new(config: NativeArtifactStoreConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &NativeArtifactStoreConfig {
        &self.config
    }

    fn installation_dir(
        &self,
        installation_id: &InstallationId,
    ) -> Result<PathBuf, NativeArtifactStoreError> {
        self.validate_root()?;
        let path = self.config.root.join(installation_id.to_string());
        match fs::create_dir(&path) {
            Ok(()) => {
                fs::set_permissions(&path, fs::Permissions::from_mode(DIRECTORY_MODE))
                    .map_err(NativeArtifactStoreError::Directory)?;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(NativeArtifactStoreError::Directory(error)),
        }
        let metadata = fs::symlink_metadata(&path).map_err(NativeArtifactStoreError::Directory)?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(NativeArtifactStoreError::DirectoryIsNotDirectory);
        }
        let expected = current_uid();
        if metadata.uid() != expected {
            return Err(NativeArtifactStoreError::DirectoryOwnerMismatch {
                expected,
                actual: metadata.uid(),
            });
        }
        let mode = metadata.mode() & 0o777;
        if mode & 0o022 != 0 {
            return Err(NativeArtifactStoreError::DirectoryPermissions(mode));
        }
        Ok(path)
    }

    fn validate_root(&self) -> Result<(), NativeArtifactStoreError> {
        let metadata =
            fs::symlink_metadata(&self.config.root).map_err(NativeArtifactStoreError::Root)?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(NativeArtifactStoreError::RootIsNotDirectory);
        }
        let expected = current_uid();
        if metadata.uid() != expected {
            return Err(NativeArtifactStoreError::RootOwnerMismatch {
                expected,
                actual: metadata.uid(),
            });
        }
        let mode = metadata.mode() & 0o777;
        if mode & 0o022 != 0 {
            return Err(NativeArtifactStoreError::RootPermissions(mode));
        }
        Ok(())
    }

    fn write_artifact(
        &self,
        directory: &Path,
        sha256: &str,
        bytes: &[u8],
    ) -> Result<PathBuf, NativeArtifactStoreError> {
        if bytes.len() as u64 > self.config.max_bytes {
            return Err(NativeArtifactStoreError::BytesTooLarge);
        }
        let name = format!("{ARTIFACT_FILE_PREFIX}{sha256}");
        let path = directory.join(&name);
        match fs::symlink_metadata(&path) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(NativeArtifactStoreError::ArtifactFileSymlink);
                }
                if !metadata.is_file() {
                    return Err(NativeArtifactStoreError::ArtifactFileIsNotRegular);
                }
                if metadata.len() != bytes.len() as u64 {
                    return Err(NativeArtifactStoreError::DigestMismatch);
                }
                // The name is the digest. Re-verify the file so a partial or
                // modified write can never be reused.
                let mut file = fs::File::open(&path).map_err(NativeArtifactStoreError::File)?;
                let mut hasher = Sha256::new();
                let mut buffer = [0_u8; 64 * 1024];
                loop {
                    let read = file
                        .read(&mut buffer)
                        .map_err(NativeArtifactStoreError::File)?;
                    if read == 0 {
                        break;
                    }
                    hasher.update(&buffer[..read]);
                }
                if hex(&hasher.finalize()) != sha256 {
                    return Err(NativeArtifactStoreError::DigestMismatch);
                }
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(NativeArtifactStoreError::File(error)),
        }

        let temporary = directory.join(format!(".{name}.tmp.{}", std::process::id()));
        let _ = fs::remove_file(&temporary);
        {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(ARTIFACT_MODE)
                .open(&temporary)
                .map_err(NativeArtifactStoreError::File)?;
            file.write_all(bytes)
                .map_err(NativeArtifactStoreError::File)?;
            file.sync_all().map_err(NativeArtifactStoreError::File)?;
        }
        fs::rename(&temporary, &path).map_err(NativeArtifactStoreError::File)?;
        Ok(path)
    }

    fn write_metadata(
        &self,
        directory: &Path,
        artifact_path: &str,
        abi: &str,
        sha256: &str,
        bytes: u64,
        file_name: &str,
    ) -> Result<(), NativeArtifactStoreError> {
        let metadata = serde_json::json!({
            "version": 1,
            "artifactPath": artifact_path,
            "abi": abi,
            "sha256": sha256,
            "bytes": bytes,
            "file": file_name,
        });
        let encoded = metadata.to_string();
        if encoded.len() as u64 > MAX_METADATA_BYTES {
            return Err(NativeArtifactStoreError::MetadataTooLarge);
        }
        let path = directory.join(METADATA_FILE);
        let temporary = directory.join(format!(".{METADATA_FILE}.tmp.{}", std::process::id()));
        let _ = fs::remove_file(&temporary);
        {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(METADATA_MODE)
                .open(&temporary)
                .map_err(NativeArtifactStoreError::Metadata)?;
            file.write_all(encoded.as_bytes())
                .map_err(NativeArtifactStoreError::Metadata)?;
            file.sync_all()
                .map_err(NativeArtifactStoreError::Metadata)?;
        }
        fs::rename(&temporary, &path).map_err(NativeArtifactStoreError::Metadata)?;
        Ok(())
    }

    fn remove_stale_artifacts(&self, directory: &Path, current: &str) {
        let Ok(entries) = fs::read_dir(directory) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.starts_with(ARTIFACT_FILE_PREFIX) && name != current {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// Removes every staged artifact for one installation. App data is not
    /// touched: uninstall cleanup of the private data directory belongs to the
    /// platform service.
    pub fn remove_installation(&self, installation_id: &InstallationId) -> io::Result<()> {
        let path = self.config.root.join(installation_id.to_string());
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "native artifact directory is not a directory",
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        }
        fs::remove_dir_all(&path)
    }
}

impl NativeArtifactTarget for NativeArtifactStore {
    type Error = NativeArtifactStoreError;

    fn stage_artifact(
        &self,
        installation_id: &InstallationId,
        artifact_path: &str,
        abi: &str,
        sha256: &str,
        bytes: &[u8],
    ) -> Result<StagedNativeArtifact, Self::Error> {
        if artifact_path.is_empty()
            || artifact_path.len() > 1024
            || artifact_path.starts_with('/')
            || artifact_path.contains('\0')
        {
            return Err(NativeArtifactStoreError::InvalidArtifactPath);
        }
        if abi.is_empty()
            || abi.len() > rumahl_core::MAX_NATIVE_ABI_LENGTH
            || !abi.bytes().all(|byte| {
                byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || matches!(byte, b'-' | b'_' | b'.')
            })
        {
            return Err(NativeArtifactStoreError::InvalidAbi);
        }
        if !valid_sha256(sha256) {
            return Err(NativeArtifactStoreError::InvalidDigest);
        }
        let actual = hex(&Sha256::digest(bytes));
        if actual != sha256 {
            return Err(NativeArtifactStoreError::DigestMismatch);
        }

        let directory = self.installation_dir(installation_id)?;
        let path = self.write_artifact(&directory, sha256, bytes)?;
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(NativeArtifactStoreError::InvalidArtifactPath)?;
        self.write_metadata(
            &directory,
            artifact_path,
            abi,
            sha256,
            bytes.len() as u64,
            file_name,
        )?;
        self.remove_stale_artifacts(&directory, file_name);
        Ok(StagedNativeArtifact {
            path,
            sha256: sha256.to_owned(),
            abi: abi.to_owned(),
            bytes: bytes.len() as u64,
        })
    }
}

/// Reads the staged executable for one installation. The target verifies the
/// metadata and refuses symlinked or replaced files.
pub fn read_staged_native_artifact(
    root: &Path,
    installation_id: &InstallationId,
) -> Result<StagedNativeArtifact, NativeArtifactReadError> {
    let directory = root.join(installation_id.to_string());
    let metadata_path = directory.join(METADATA_FILE);
    let metadata = fs::symlink_metadata(&metadata_path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => NativeArtifactReadError::Missing,
        _ => NativeArtifactReadError::Metadata(error),
    })?;
    if metadata.file_type().is_symlink() {
        return Err(NativeArtifactReadError::MetadataMalformed);
    }
    if !metadata.is_file() {
        return Err(NativeArtifactReadError::MetadataMalformed);
    }
    if metadata.len() > MAX_METADATA_BYTES {
        return Err(NativeArtifactReadError::MetadataTooLarge);
    }
    let bytes = fs::read(&metadata_path).map_err(NativeArtifactReadError::Metadata)?;
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| NativeArtifactReadError::MetadataMalformed)?;
    let object = value
        .as_object()
        .filter(|object| object.len() == 6)
        .ok_or(NativeArtifactReadError::MetadataMalformed)?;
    if object.get("version") != Some(&serde_json::json!(1)) {
        return Err(NativeArtifactReadError::MetadataMalformed);
    }
    let _artifact_path = object
        .get("artifactPath")
        .and_then(|value| value.as_str())
        .filter(|value| {
            !value.is_empty()
                && value.len() <= 1024
                && !value.starts_with('/')
                && !value.contains('\0')
        })
        .ok_or(NativeArtifactReadError::MetadataMalformed)?;
    let abi = object
        .get("abi")
        .and_then(|value| value.as_str())
        .filter(|value| {
            !value.is_empty()
                && value.len() <= rumahl_core::MAX_NATIVE_ABI_LENGTH
                && value.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'-' | b'_' | b'.')
                })
        })
        .ok_or(NativeArtifactReadError::MetadataMalformed)?;
    let sha256 = object
        .get("sha256")
        .and_then(|value| value.as_str())
        .filter(|value| valid_sha256(value))
        .ok_or(NativeArtifactReadError::MetadataMalformed)?;
    let size = object
        .get("bytes")
        .and_then(|value| value.as_u64())
        .filter(|value| *value > 0 && *value <= MAX_NATIVE_ARTIFACT_BYTES)
        .ok_or(NativeArtifactReadError::MetadataMalformed)?;
    let file = object
        .get("file")
        .and_then(|value| value.as_str())
        .filter(|value| {
            value
                .strip_prefix(ARTIFACT_FILE_PREFIX)
                .is_some_and(|digest| digest == sha256)
                && !value.contains('/')
                && !value.contains('\0')
        })
        .ok_or(NativeArtifactReadError::MetadataMalformed)?;
    let path = directory.join(file);
    let file_metadata = fs::symlink_metadata(&path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => NativeArtifactReadError::Missing,
        _ => NativeArtifactReadError::Metadata(error),
    })?;
    if file_metadata.file_type().is_symlink() {
        return Err(NativeArtifactReadError::FileSymlink);
    }
    if !file_metadata.is_file() {
        return Err(NativeArtifactReadError::FileIsNotRegular);
    }
    if file_metadata.len() != size {
        return Err(NativeArtifactReadError::TooLarge);
    }
    Ok(StagedNativeArtifact {
        path,
        sha256: sha256.to_owned(),
        abi: abi.to_owned(),
        bytes: size,
    })
}

fn valid_sha256(value: &str) -> bool {
    value.len() == SHA256_HEX_LENGTH
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn current_uid() -> u32 {
    unsafe { libc::getuid() }
}

fn hex(value: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(value.len() * 2);
    for byte in value {
        encoded.push(DIGITS[(byte >> 4) as usize] as char);
        encoded.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    encoded
}

impl fmt::Display for NativeArtifactUnavailable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "native artifact staging is not configured")
    }
}

impl Error for NativeArtifactUnavailable {}

impl fmt::Display for NativeArtifactStoreConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RootMustBeAbsolute => write!(formatter, "native artifact root must be absolute"),
            Self::InvalidMaxBytes => write!(formatter, "native artifact byte limit is invalid"),
        }
    }
}

impl Error for NativeArtifactStoreConfigError {}

impl fmt::Display for NativeArtifactStoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Root(error) => write!(formatter, "native artifact root is unavailable: {error}"),
            Self::RootIsNotDirectory => {
                write!(formatter, "native artifact root is not a directory")
            }
            Self::RootOwnerMismatch { .. } => {
                write!(formatter, "native artifact root has an unexpected owner")
            }
            Self::RootPermissions(mode) => {
                write!(
                    formatter,
                    "native artifact root is writable by others ({mode:o})"
                )
            }
            Self::InvalidArtifactPath => write!(formatter, "native artifact path is invalid"),
            Self::InvalidAbi => write!(formatter, "native artifact ABI is invalid"),
            Self::InvalidDigest => write!(formatter, "native artifact digest is invalid"),
            Self::BytesTooLarge => write!(formatter, "native artifact exceeds the size limit"),
            Self::DigestMismatch => write!(formatter, "native artifact digest does not match"),
            Self::Directory(error) => {
                write!(formatter, "native artifact directory failed: {error}")
            }
            Self::DirectoryIsNotDirectory => {
                write!(formatter, "native artifact directory is not a directory")
            }
            Self::DirectoryOwnerMismatch { .. } => {
                write!(
                    formatter,
                    "native artifact directory has an unexpected owner"
                )
            }
            Self::DirectoryPermissions(mode) => write!(
                formatter,
                "native artifact directory is writable by others ({mode:o})"
            ),
            Self::File(error) => write!(formatter, "native artifact file failed: {error}"),
            Self::FileIsNotRegular => write!(formatter, "native artifact is not a regular file"),
            Self::FileTooLarge => write!(formatter, "native artifact file exceeds the size limit"),
            Self::Metadata(error) => write!(formatter, "native artifact metadata failed: {error}"),
            Self::MetadataTooLarge => {
                write!(formatter, "native artifact metadata exceeds the limit")
            }
            Self::MetadataMalformed => write!(formatter, "native artifact metadata is malformed"),
            Self::ArtifactFileIsNotRegular => {
                write!(formatter, "staged native artifact is not a regular file")
            }
            Self::ArtifactFileSymlink => write!(formatter, "staged native artifact is a symlink"),
        }
    }
}

impl Error for NativeArtifactStoreError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Root(error)
            | Self::Directory(error)
            | Self::File(error)
            | Self::Metadata(error) => Some(error),
            _ => None,
        }
    }
}

impl fmt::Display for NativeArtifactReadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing => write!(formatter, "native artifact is not staged"),
            Self::Metadata(error) => write!(formatter, "native artifact metadata failed: {error}"),
            Self::MetadataTooLarge => {
                write!(formatter, "native artifact metadata exceeds the limit")
            }
            Self::MetadataMalformed => write!(formatter, "native artifact metadata is malformed"),
            Self::FileIsNotRegular => {
                write!(formatter, "staged native artifact is not a regular file")
            }
            Self::FileSymlink => write!(formatter, "staged native artifact is a symlink"),
            Self::TooLarge => write!(formatter, "staged native artifact has an unexpected size"),
        }
    }
}

impl Error for NativeArtifactReadError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Metadata(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(root: &Path) -> NativeArtifactStore {
        NativeArtifactStore::new(NativeArtifactStoreConfig::with_default_limit(root).unwrap())
    }

    #[test]
    fn stages_and_reads_content_addressed_artifacts() {
        let directory = tempfile::tempdir().unwrap();
        let store = store(directory.path());
        let installation = InstallationId::new();
        let bytes = b"#!/bin/sh\necho hello\n";
        let digest = hex(&Sha256::digest(bytes));

        let staged = store
            .stage_artifact(
                &installation,
                "runtime/helper",
                "x86_64-unknown-linux-gnu",
                &digest,
                bytes,
            )
            .unwrap();
        assert_eq!(staged.sha256(), digest);
        assert!(staged.path().is_file());

        let read = read_staged_native_artifact(directory.path(), &installation).unwrap();
        assert_eq!(read.sha256(), digest);
        assert_eq!(read.abi(), "x86_64-unknown-linux-gnu");
        assert_eq!(read.bytes(), bytes.len() as u64);
        assert_eq!(fs::read(read.path()).unwrap(), bytes);
    }

    #[test]
    fn rejects_digest_mismatches_and_oversized_artifacts() {
        let directory = tempfile::tempdir().unwrap();
        let store = store(directory.path());
        let installation = InstallationId::new();
        let digest = hex(&Sha256::digest(b"expected"));

        assert!(matches!(
            store.stage_artifact(
                &installation,
                "runtime/helper",
                "x86_64-unknown-linux-gnu",
                &digest,
                b"other",
            ),
            Err(NativeArtifactStoreError::DigestMismatch)
        ));

        let too_large = vec![0_u8; MAX_NATIVE_ARTIFACT_BYTES as usize + 1];
        assert!(matches!(
            store.stage_artifact(
                &installation,
                "runtime/helper",
                "x86_64-unknown-linux-gnu",
                &hex(&Sha256::digest(&too_large)),
                &too_large,
            ),
            Err(NativeArtifactStoreError::BytesTooLarge)
        ));
    }

    #[test]
    fn replaces_old_versions_and_removes_only_artifacts() {
        let directory = tempfile::tempdir().unwrap();
        let store = store(directory.path());
        let installation = InstallationId::new();
        let first = b"first";
        let second = b"second";
        store
            .stage_artifact(
                &installation,
                "runtime/helper",
                "x86_64-unknown-linux-gnu",
                &hex(&Sha256::digest(first)),
                first,
            )
            .unwrap();
        store
            .stage_artifact(
                &installation,
                "runtime/helper",
                "x86_64-unknown-linux-gnu",
                &hex(&Sha256::digest(second)),
                second,
            )
            .unwrap();
        let entries = fs::read_dir(directory.path().join(installation.to_string()))
            .unwrap()
            .flatten()
            .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
            .collect::<Vec<_>>();
        assert_eq!(
            entries
                .iter()
                .filter(|name| name.starts_with(ARTIFACT_FILE_PREFIX))
                .count(),
            1
        );
    }

    #[test]
    fn refuses_symlinked_metadata_and_artifacts() {
        let directory = tempfile::tempdir().unwrap();
        let store = store(directory.path());
        let installation = InstallationId::new();
        let bytes = b"binary";
        store
            .stage_artifact(
                &installation,
                "runtime/helper",
                "x86_64-unknown-linux-gnu",
                &hex(&Sha256::digest(bytes)),
                bytes,
            )
            .unwrap();
        let installation_dir = directory.path().join(installation.to_string());
        let outside = directory.path().join("outside");
        fs::write(&outside, b"outside").unwrap();

        let artifact = read_staged_native_artifact(directory.path(), &installation).unwrap();
        fs::remove_file(artifact.path()).unwrap();
        std::os::unix::fs::symlink(&outside, artifact.path()).unwrap();
        assert!(matches!(
            read_staged_native_artifact(directory.path(), &installation),
            Err(NativeArtifactReadError::FileSymlink)
        ));

        fs::remove_file(installation_dir.join(METADATA_FILE)).unwrap();
        std::os::unix::fs::symlink(&outside, installation_dir.join(METADATA_FILE)).unwrap();
        assert!(matches!(
            read_staged_native_artifact(directory.path(), &installation),
            Err(NativeArtifactReadError::MetadataMalformed)
        ));
    }
}
