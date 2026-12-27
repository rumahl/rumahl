//! Publication of verified native artifacts for system apps and services.
//!
//! Native payloads are installed outside the web asset tree, owner-only and
//! without symlinks. Every artifact is re-hashed while copying so a file
//! swapped after verification fails closed.

use std::error::Error;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use rumahl_core::{InstallationId, RuntimeEntrypointTarget};
use sha2::{Digest, Sha256};

use crate::verifier::VerifiedPackage;

#[derive(Debug, Clone)]
pub struct NativeArtifactPublisherConfig {
    root: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeArtifactPublisherConfigError {
    RootMustBeAbsolute,
}

#[derive(Debug, Clone)]
pub struct NativeArtifactPublisher {
    config: NativeArtifactPublisherConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedNativeArtifacts {
    installation_id: InstallationId,
    path: PathBuf,
    file_count: usize,
    total_bytes: u64,
}

#[derive(Debug)]
pub enum NativeArtifactPublishError {
    CreateRoot(io::Error),
    AlreadyPublished(String),
    MissingArtifact,
    SourceSymlink(String),
    SourceRead {
        path: String,
        source: io::Error,
    },
    DestinationWrite {
        path: String,
        source: io::Error,
    },
    SizeMismatch {
        path: String,
        expected: u64,
        actual: u64,
    },
    DigestMismatch(String),
    Commit(io::Error),
}

impl NativeArtifactPublisherConfig {
    pub fn new(root: impl Into<PathBuf>) -> Result<Self, NativeArtifactPublisherConfigError> {
        let root = root.into();
        if !root.is_absolute() {
            return Err(NativeArtifactPublisherConfigError::RootMustBeAbsolute);
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl NativeArtifactPublisher {
    pub fn new(config: NativeArtifactPublisherConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &NativeArtifactPublisherConfig {
        &self.config
    }

    pub fn publish(
        &self,
        installation_id: &InstallationId,
        package_root: &Path,
        package: &VerifiedPackage,
    ) -> Result<PublishedNativeArtifacts, NativeArtifactPublishError> {
        let artifacts = native_files(package);
        if artifacts.is_empty() {
            return Err(NativeArtifactPublishError::MissingArtifact);
        }
        fs::create_dir_all(&self.config.root).map_err(NativeArtifactPublishError::CreateRoot)?;
        fs::set_permissions(&self.config.root, fs::Permissions::from_mode(0o700))
            .map_err(NativeArtifactPublishError::CreateRoot)?;

        let target = self.config.root.join(installation_id.to_string());
        match fs::symlink_metadata(&target) {
            Ok(_) => {
                return Err(NativeArtifactPublishError::AlreadyPublished(
                    target.to_string_lossy().into_owned(),
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(NativeArtifactPublishError::CreateRoot(error)),
        }

        let staging = self
            .config
            .root
            .join(format!(".staging-{}", InstallationId::new()));
        fs::create_dir(&staging).map_err(NativeArtifactPublishError::CreateRoot)?;
        fs::set_permissions(&staging, fs::Permissions::from_mode(0o700))
            .map_err(NativeArtifactPublishError::CreateRoot)?;

        let result = write_artifacts(&staging, package_root, &artifacts);
        match result {
            Ok((file_count, total_bytes)) => {
                fs::rename(&staging, &target).map_err(NativeArtifactPublishError::Commit)?;
                Ok(PublishedNativeArtifacts {
                    installation_id: *installation_id,
                    path: target,
                    file_count,
                    total_bytes,
                })
            }
            Err(error) => {
                let _ = fs::remove_dir_all(&staging);
                Err(error)
            }
        }
    }
}

fn native_files(
    package: &VerifiedPackage,
) -> Vec<(&rumahl_core::PackagePath, &crate::verifier::VerifiedFile)> {
    let entrypoints = package.manifest().app().runtime().entrypoints();
    package
        .files()
        .iter()
        .filter(|file| {
            entrypoints.iter().any(|entrypoint| {
                matches!(
                    entrypoint.target(),
                    RuntimeEntrypointTarget::NativeArtifact(artifact)
                        if artifact.path() == file.path()
                )
            })
        })
        .map(|file| (file.path(), file))
        .collect()
}

fn write_artifacts(
    staging: &Path,
    package_root: &Path,
    artifacts: &[(&rumahl_core::PackagePath, &crate::verifier::VerifiedFile)],
) -> Result<(usize, u64), NativeArtifactPublishError> {
    let mut total_bytes = 0_u64;
    for (path, file) in artifacts {
        let relative = path.as_str();
        if let Some(parent) = Path::new(relative).parent()
            && !parent.as_os_str().is_empty()
        {
            let directory = staging.join(parent);
            fs::create_dir_all(&directory).map_err(NativeArtifactPublishError::CreateRoot)?;
            fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
                .map_err(NativeArtifactPublishError::CreateRoot)?;
        }
        total_bytes = total_bytes.saturating_add(copy_verified(
            &package_root.join(relative),
            &staging.join(relative),
            file.size(),
            file.sha256(),
            relative,
        )?);
    }
    Ok((artifacts.len(), total_bytes))
}

fn copy_verified(
    source: &Path,
    destination: &Path,
    expected_size: u64,
    expected_digest: &[u8; 32],
    relative: &str,
) -> Result<u64, NativeArtifactPublishError> {
    let metadata =
        fs::symlink_metadata(source).map_err(|error| NativeArtifactPublishError::SourceRead {
            path: relative.to_owned(),
            source: error,
        })?;
    if metadata.file_type().is_symlink() {
        return Err(NativeArtifactPublishError::SourceSymlink(
            relative.to_owned(),
        ));
    }

    let mut input = File::open(source).map_err(|error| NativeArtifactPublishError::SourceRead {
        path: relative.to_owned(),
        source: error,
    })?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o500)
        .open(destination)
        .map_err(|error| NativeArtifactPublishError::DestinationWrite {
            path: relative.to_owned(),
            source: error,
        })?;

    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    let mut total = 0_u64;
    loop {
        let read =
            input
                .read(&mut buffer)
                .map_err(|error| NativeArtifactPublishError::SourceRead {
                    path: relative.to_owned(),
                    source: error,
                })?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        if total > expected_size {
            return Err(NativeArtifactPublishError::SizeMismatch {
                path: relative.to_owned(),
                expected: expected_size,
                actual: total,
            });
        }
        hasher.update(&buffer[..read]);
        output.write_all(&buffer[..read]).map_err(|error| {
            NativeArtifactPublishError::DestinationWrite {
                path: relative.to_owned(),
                source: error,
            }
        })?;
    }
    if total != expected_size {
        return Err(NativeArtifactPublishError::SizeMismatch {
            path: relative.to_owned(),
            expected: expected_size,
            actual: total,
        });
    }
    let digest: [u8; 32] = hasher.finalize().into();
    if &digest != expected_digest {
        return Err(NativeArtifactPublishError::DigestMismatch(
            relative.to_owned(),
        ));
    }
    output
        .sync_all()
        .map_err(|error| NativeArtifactPublishError::DestinationWrite {
            path: relative.to_owned(),
            source: error,
        })?;
    Ok(total)
}

impl PublishedNativeArtifacts {
    pub fn installation_id(&self) -> &InstallationId {
        &self.installation_id
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn file_count(&self) -> usize {
        self.file_count
    }

    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }
}

impl fmt::Display for NativeArtifactPublisherConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RootMustBeAbsolute => write!(f, "native artifact root must be absolute"),
        }
    }
}

impl Error for NativeArtifactPublisherConfigError {}

impl fmt::Display for NativeArtifactPublishError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CreateRoot(_) => write!(f, "native artifact root could not be prepared"),
            Self::AlreadyPublished(path) => {
                write!(f, "native artifacts are already published at '{path}'")
            }
            Self::MissingArtifact => write!(f, "package declares no native artifact payload"),
            Self::SourceSymlink(path) => {
                write!(f, "native artifact '{path}' must not be a symlink")
            }
            Self::SourceRead { path, source } => {
                write!(f, "native artifact '{path}' could not be read: {source}")
            }
            Self::DestinationWrite { path, source } => {
                write!(f, "native artifact '{path}' could not be written: {source}")
            }
            Self::SizeMismatch {
                path,
                expected,
                actual,
            } => write!(
                f,
                "native artifact '{path}' has {actual} bytes but the manifest declares {expected}"
            ),
            Self::DigestMismatch(path) => {
                write!(f, "native artifact '{path}' does not match its digest")
            }
            Self::Commit(_) => write!(f, "native artifact tree could not be committed"),
        }
    }
}

impl Error for NativeArtifactPublishError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::CreateRoot(error) | Self::Commit(error) => Some(error),
            Self::SourceRead { source, .. } | Self::DestinationWrite { source, .. } => Some(source),
            Self::AlreadyPublished(_)
            | Self::MissingArtifact
            | Self::SourceSymlink(_)
            | Self::SizeMismatch { .. }
            | Self::DigestMismatch(_) => None,
        }
    }
}
