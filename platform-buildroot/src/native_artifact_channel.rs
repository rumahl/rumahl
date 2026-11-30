//! Authenticated Unix channel for staging native artifacts.
//!
//! The platform service has no write access to the supervisor's artifact
//! directory. It sends the verified executable bytes over an owner-group socket
//! and the supervisor performs the digest check and the write.

use std::error::Error;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rumahl_core::{InstallationId, NativeArtifact};
use sha2::{Digest, Sha256};

use crate::native_artifact_importer::MAX_NATIVE_ARTIFACT_BYTES;
use crate::runtime_secrets::peer_uid;
use crate::{NativeArtifactImporter, NativeArtifactTarget, StagedNativeArtifact};

pub(crate) const PROTOCOL_MAGIC: &[u8; 4] = b"NPA1";
pub(crate) const OP_STAGE: u8 = 1;
pub(crate) const STATUS_OK: u8 = 0;
pub(crate) const STATUS_REJECTED: u8 = 2;
const HEADER_LENGTH: usize = 6;
const STAGE_FIELD_COUNT: u8 = 5;
const MAX_STRING_FIELD: usize = 1024;
const OWNER_ONLY_SOCKET_MODE: u32 = 0o600;
const OWNER_GROUP_SOCKET_MODE: u32 = 0o660;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_REQUEST_BYTES: u64 =
    MAX_NATIVE_ARTIFACT_BYTES + (STAGE_FIELD_COUNT as u64 * (4 + MAX_STRING_FIELD as u64));

#[derive(Debug, Clone)]
pub struct UnixNativeArtifactImporterConfig {
    socket_path: PathBuf,
    expected_peer_uid: u32,
    timeout: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnixNativeArtifactImporterConfigError {
    SocketPathMustBeAbsolute,
    ZeroTimeout,
}

#[derive(Debug)]
pub struct UnixNativeArtifactImporter {
    config: UnixNativeArtifactImporterConfig,
}

#[derive(Debug)]
pub enum UnixNativeArtifactImporterError {
    ArtifactSymlink,
    ArtifactNotRegular,
    ArtifactTooLarge,
    ArtifactRead(io::Error),
    EmptyArtifact,
    FieldTooLarge,
    Connect(io::Error),
    PeerCredentials(io::Error),
    UnexpectedPeerUid { expected: u32, actual: u32 },
    Write(io::Error),
    Read(io::Error),
    InvalidResponse,
    Rejected,
}

#[derive(Debug, Clone)]
pub struct UnixNativeArtifactServerConfig {
    socket_path: PathBuf,
    expected_peer_uid: u32,
    timeout: Duration,
    socket_mode: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnixNativeArtifactServerConfigError {
    SocketPathMustBeAbsolute,
    ZeroTimeout,
    InvalidSocketMode,
}

pub struct UnixNativeArtifactServer<T> {
    config: UnixNativeArtifactServerConfig,
    listener: UnixListener,
    target: T,
}

#[derive(Debug)]
pub enum UnixNativeArtifactServerError {
    Bind(io::Error),
    SetSocketPermissions(io::Error),
    Accept(io::Error),
    ConfigureConnection(io::Error),
    PeerCredentials(io::Error),
    UnexpectedPeerUid { expected: u32, actual: u32 },
    Read(io::Error),
    InvalidRequest,
    Target,
    Write(io::Error),
}

struct StageRequest {
    installation_id: InstallationId,
    artifact_path: String,
    abi: String,
    sha256: String,
    bytes: Vec<u8>,
}

impl UnixNativeArtifactImporterConfig {
    pub fn new(
        socket_path: impl Into<PathBuf>,
        expected_peer_uid: u32,
    ) -> Result<Self, UnixNativeArtifactImporterConfigError> {
        Self::with_timeout(socket_path, expected_peer_uid, DEFAULT_TIMEOUT)
    }

    pub fn with_timeout(
        socket_path: impl Into<PathBuf>,
        expected_peer_uid: u32,
        timeout: Duration,
    ) -> Result<Self, UnixNativeArtifactImporterConfigError> {
        let socket_path = socket_path.into();
        if !socket_path.is_absolute() {
            return Err(UnixNativeArtifactImporterConfigError::SocketPathMustBeAbsolute);
        }
        if timeout.is_zero() {
            return Err(UnixNativeArtifactImporterConfigError::ZeroTimeout);
        }
        Ok(Self {
            socket_path,
            expected_peer_uid,
            timeout,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn expected_peer_uid(&self) -> u32 {
        self.expected_peer_uid
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }
}

impl UnixNativeArtifactServerConfig {
    pub fn new(
        socket_path: impl Into<PathBuf>,
        expected_peer_uid: u32,
    ) -> Result<Self, UnixNativeArtifactServerConfigError> {
        Self::with_timeout(socket_path, expected_peer_uid, DEFAULT_TIMEOUT)
    }

    pub fn with_timeout(
        socket_path: impl Into<PathBuf>,
        expected_peer_uid: u32,
        timeout: Duration,
    ) -> Result<Self, UnixNativeArtifactServerConfigError> {
        let socket_path = socket_path.into();
        if !socket_path.is_absolute() {
            return Err(UnixNativeArtifactServerConfigError::SocketPathMustBeAbsolute);
        }
        if timeout.is_zero() {
            return Err(UnixNativeArtifactServerConfigError::ZeroTimeout);
        }
        Ok(Self {
            socket_path,
            expected_peer_uid,
            timeout,
            socket_mode: OWNER_ONLY_SOCKET_MODE,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn expected_peer_uid(&self) -> u32 {
        self.expected_peer_uid
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    pub fn socket_mode(&self) -> u32 {
        self.socket_mode
    }

    pub fn with_socket_mode(
        mut self,
        socket_mode: u32,
    ) -> Result<Self, UnixNativeArtifactServerConfigError> {
        if !matches!(
            socket_mode,
            OWNER_ONLY_SOCKET_MODE | OWNER_GROUP_SOCKET_MODE
        ) {
            return Err(UnixNativeArtifactServerConfigError::InvalidSocketMode);
        }
        self.socket_mode = socket_mode;
        Ok(self)
    }
}

impl UnixNativeArtifactImporter {
    pub fn new(config: UnixNativeArtifactImporterConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &UnixNativeArtifactImporterConfig {
        &self.config
    }

    fn exchange(&self, request: &StageRequest) -> Result<(), UnixNativeArtifactImporterError> {
        let mut stream = UnixStream::connect(&self.config.socket_path)
            .map_err(UnixNativeArtifactImporterError::Connect)?;
        stream
            .set_read_timeout(Some(self.config.timeout))
            .map_err(UnixNativeArtifactImporterError::Connect)?;
        stream
            .set_write_timeout(Some(self.config.timeout))
            .map_err(UnixNativeArtifactImporterError::Connect)?;

        let actual_uid =
            peer_uid(&stream).map_err(UnixNativeArtifactImporterError::PeerCredentials)?;
        if actual_uid != self.config.expected_peer_uid {
            return Err(UnixNativeArtifactImporterError::UnexpectedPeerUid {
                expected: self.config.expected_peer_uid,
                actual: actual_uid,
            });
        }

        let fields = [
            request.installation_id.to_string(),
            request.artifact_path.clone(),
            request.abi.clone(),
            request.sha256.clone(),
            request.bytes.len().to_string(),
        ];
        let mut encoded = Vec::with_capacity(
            request.bytes.len() + fields.iter().map(|field| field.len() + 4).sum::<usize>() + 6,
        );
        encoded.extend_from_slice(PROTOCOL_MAGIC);
        encoded.push(OP_STAGE);
        encoded.push(STAGE_FIELD_COUNT);
        for field in fields {
            let length = u32::try_from(field.len())
                .map_err(|_| UnixNativeArtifactImporterError::FieldTooLarge)?;
            encoded.extend_from_slice(&length.to_be_bytes());
            encoded.extend_from_slice(field.as_bytes());
        }
        encoded.extend_from_slice(&request.bytes);
        stream
            .write_all(&encoded)
            .map_err(UnixNativeArtifactImporterError::Write)?;
        stream
            .shutdown(std::net::Shutdown::Write)
            .map_err(UnixNativeArtifactImporterError::Write)?;

        let mut response = [0_u8; 5];
        stream
            .read_exact(&mut response)
            .map_err(UnixNativeArtifactImporterError::Read)?;
        if &response[..4] != PROTOCOL_MAGIC {
            return Err(UnixNativeArtifactImporterError::InvalidResponse);
        }
        match response[4] {
            STATUS_OK => Ok(()),
            STATUS_REJECTED => Err(UnixNativeArtifactImporterError::Rejected),
            _ => Err(UnixNativeArtifactImporterError::InvalidResponse),
        }
    }
}

impl NativeArtifactImporter for UnixNativeArtifactImporter {
    type Error = UnixNativeArtifactImporterError;

    fn stage_artifact(
        &self,
        installation_id: &InstallationId,
        package_root: &Path,
        artifact: &NativeArtifact,
    ) -> Result<StagedNativeArtifact, Self::Error> {
        let path = package_root.join(artifact.path().as_str());
        let metadata =
            fs::symlink_metadata(&path).map_err(UnixNativeArtifactImporterError::ArtifactRead)?;
        if metadata.file_type().is_symlink() {
            return Err(UnixNativeArtifactImporterError::ArtifactSymlink);
        }
        if !metadata.is_file() {
            return Err(UnixNativeArtifactImporterError::ArtifactNotRegular);
        }
        if metadata.len() == 0 {
            return Err(UnixNativeArtifactImporterError::EmptyArtifact);
        }
        if metadata.len() > MAX_NATIVE_ARTIFACT_BYTES {
            return Err(UnixNativeArtifactImporterError::ArtifactTooLarge);
        }
        let file = File::open(&path).map_err(UnixNativeArtifactImporterError::ArtifactRead)?;
        let mut bytes = Vec::with_capacity(metadata.len() as usize);
        file.take(MAX_NATIVE_ARTIFACT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(UnixNativeArtifactImporterError::ArtifactRead)?;
        if bytes.len() as u64 > MAX_NATIVE_ARTIFACT_BYTES {
            return Err(UnixNativeArtifactImporterError::ArtifactTooLarge);
        }
        if bytes.is_empty() {
            return Err(UnixNativeArtifactImporterError::EmptyArtifact);
        }
        let sha256 = hex(&Sha256::digest(&bytes));
        self.exchange(&StageRequest {
            installation_id: *installation_id,
            artifact_path: artifact.path().as_str().to_owned(),
            abi: artifact.abi().to_owned(),
            sha256: sha256.clone(),
            bytes,
        })?;
        Ok(StagedNativeArtifact::new(
            path,
            sha256,
            artifact.abi(),
            metadata.len(),
        ))
    }
}

impl<T> UnixNativeArtifactServer<T>
where
    T: NativeArtifactTarget,
{
    pub fn bind(
        config: UnixNativeArtifactServerConfig,
        target: T,
    ) -> Result<Self, UnixNativeArtifactServerError> {
        let listener =
            UnixListener::bind(&config.socket_path).map_err(UnixNativeArtifactServerError::Bind)?;
        fs::set_permissions(
            &config.socket_path,
            fs::Permissions::from_mode(config.socket_mode),
        )
        .map_err(UnixNativeArtifactServerError::SetSocketPermissions)?;
        Ok(Self {
            config,
            listener,
            target,
        })
    }

    pub fn serve_once(&self) -> Result<(), UnixNativeArtifactServerError> {
        let (mut stream, _) = self
            .listener
            .accept()
            .map_err(UnixNativeArtifactServerError::Accept)?;
        stream
            .set_read_timeout(Some(self.config.timeout))
            .map_err(UnixNativeArtifactServerError::ConfigureConnection)?;
        stream
            .set_write_timeout(Some(self.config.timeout))
            .map_err(UnixNativeArtifactServerError::ConfigureConnection)?;

        let actual_uid =
            peer_uid(&stream).map_err(UnixNativeArtifactServerError::PeerCredentials)?;
        if actual_uid != self.config.expected_peer_uid {
            let _ = write_response(&mut stream, STATUS_REJECTED);
            return Err(UnixNativeArtifactServerError::UnexpectedPeerUid {
                expected: self.config.expected_peer_uid,
                actual: actual_uid,
            });
        }

        let request = match parse_request(&mut stream) {
            Ok(request) => request,
            Err(error) => {
                let _ = write_response(&mut stream, STATUS_REJECTED);
                return Err(error);
            }
        };
        match self.target.stage_artifact(
            &request.installation_id,
            &request.artifact_path,
            &request.abi,
            &request.sha256,
            &request.bytes,
        ) {
            Ok(_) => {
                write_response(&mut stream, STATUS_OK).map_err(UnixNativeArtifactServerError::Write)
            }
            Err(_) => {
                let _ = write_response(&mut stream, STATUS_REJECTED);
                Err(UnixNativeArtifactServerError::Target)
            }
        }
    }
}

fn parse_request(stream: &mut UnixStream) -> Result<StageRequest, UnixNativeArtifactServerError> {
    let mut header = [0_u8; HEADER_LENGTH];
    stream
        .read_exact(&mut header)
        .map_err(UnixNativeArtifactServerError::Read)?;
    if &header[..4] != PROTOCOL_MAGIC || header[4] != OP_STAGE || header[5] != STAGE_FIELD_COUNT {
        return Err(UnixNativeArtifactServerError::InvalidRequest);
    }
    let mut fields = Vec::with_capacity(STAGE_FIELD_COUNT as usize);
    let mut total = HEADER_LENGTH as u64;
    for _ in 0..STAGE_FIELD_COUNT {
        let mut length_bytes = [0_u8; 4];
        stream
            .read_exact(&mut length_bytes)
            .map_err(UnixNativeArtifactServerError::Read)?;
        let length = u32::from_be_bytes(length_bytes) as usize;
        if length == 0 || length > MAX_STRING_FIELD {
            return Err(UnixNativeArtifactServerError::InvalidRequest);
        }
        total = total
            .checked_add(length_bytes.len() as u64 + length as u64)
            .ok_or(UnixNativeArtifactServerError::InvalidRequest)?;
        if total > MAX_REQUEST_BYTES {
            return Err(UnixNativeArtifactServerError::InvalidRequest);
        }
        let mut field = vec![0_u8; length];
        stream
            .read_exact(&mut field)
            .map_err(UnixNativeArtifactServerError::Read)?;
        let field =
            String::from_utf8(field).map_err(|_| UnixNativeArtifactServerError::InvalidRequest)?;
        fields.push(field);
    }

    let mut fields = fields.into_iter();
    let installation_id = InstallationId::parse(
        &fields
            .next()
            .ok_or(UnixNativeArtifactServerError::InvalidRequest)?,
    )
    .map_err(|_| UnixNativeArtifactServerError::InvalidRequest)?;
    let artifact_path = fields
        .next()
        .ok_or(UnixNativeArtifactServerError::InvalidRequest)?;
    let abi = fields
        .next()
        .ok_or(UnixNativeArtifactServerError::InvalidRequest)?;
    let sha256 = fields
        .next()
        .ok_or(UnixNativeArtifactServerError::InvalidRequest)?;
    let length = fields
        .next()
        .ok_or(UnixNativeArtifactServerError::InvalidRequest)?
        .parse::<u64>()
        .map_err(|_| UnixNativeArtifactServerError::InvalidRequest)?;
    if length == 0 || length > MAX_NATIVE_ARTIFACT_BYTES {
        return Err(UnixNativeArtifactServerError::InvalidRequest);
    }
    let mut bytes = vec![0_u8; length as usize];
    stream
        .read_exact(&mut bytes)
        .map_err(UnixNativeArtifactServerError::Read)?;
    Ok(StageRequest {
        installation_id,
        artifact_path,
        abi,
        sha256,
        bytes,
    })
}

fn write_response(stream: &mut UnixStream, status: u8) -> io::Result<()> {
    let mut response = [0_u8; 5];
    response[..4].copy_from_slice(PROTOCOL_MAGIC);
    response[4] = status;
    stream.write_all(&response)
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

impl fmt::Display for UnixNativeArtifactImporterConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SocketPathMustBeAbsolute => {
                write!(formatter, "native artifact socket path must be absolute")
            }
            Self::ZeroTimeout => write!(formatter, "native artifact timeout must be non-zero"),
        }
    }
}

impl Error for UnixNativeArtifactImporterConfigError {}

impl fmt::Display for UnixNativeArtifactImporterError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ArtifactSymlink => write!(formatter, "native artifact is a symlink"),
            Self::ArtifactNotRegular => write!(formatter, "native artifact is not a regular file"),
            Self::ArtifactTooLarge => write!(formatter, "native artifact exceeds the size limit"),
            Self::ArtifactRead(error) => write!(formatter, "native artifact read failed: {error}"),
            Self::EmptyArtifact => write!(formatter, "native artifact is empty"),
            Self::FieldTooLarge => write!(formatter, "native artifact request field is too large"),
            Self::Connect(error) => write!(formatter, "native artifact socket failed: {error}"),
            Self::PeerCredentials(error) => {
                write!(
                    formatter,
                    "native artifact peer credentials failed: {error}"
                )
            }
            Self::UnexpectedPeerUid { .. } => {
                write!(formatter, "native artifact socket peer is not the platform")
            }
            Self::Write(error) => {
                write!(formatter, "native artifact request write failed: {error}")
            }
            Self::Read(error) => write!(formatter, "native artifact response read failed: {error}"),
            Self::InvalidResponse => write!(formatter, "native artifact response is invalid"),
            Self::Rejected => write!(formatter, "native artifact staging was rejected"),
        }
    }
}

impl Error for UnixNativeArtifactImporterError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::ArtifactRead(error)
            | Self::Connect(error)
            | Self::PeerCredentials(error)
            | Self::Write(error)
            | Self::Read(error) => Some(error),
            _ => None,
        }
    }
}

impl fmt::Display for UnixNativeArtifactServerConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SocketPathMustBeAbsolute => {
                write!(formatter, "native artifact socket path must be absolute")
            }
            Self::ZeroTimeout => write!(formatter, "native artifact timeout must be non-zero"),
            Self::InvalidSocketMode => write!(formatter, "native artifact socket mode is invalid"),
        }
    }
}

impl Error for UnixNativeArtifactServerConfigError {}

impl fmt::Display for UnixNativeArtifactServerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bind(error) => write!(formatter, "native artifact socket bind failed: {error}"),
            Self::SetSocketPermissions(error) => {
                write!(
                    formatter,
                    "native artifact socket permissions failed: {error}"
                )
            }
            Self::Accept(error) => write!(formatter, "native artifact accept failed: {error}"),
            Self::ConfigureConnection(error) => {
                write!(formatter, "native artifact connection failed: {error}")
            }
            Self::PeerCredentials(error) => {
                write!(
                    formatter,
                    "native artifact peer credentials failed: {error}"
                )
            }
            Self::UnexpectedPeerUid { .. } => {
                write!(formatter, "native artifact socket peer is not the platform")
            }
            Self::Read(error) => write!(formatter, "native artifact request read failed: {error}"),
            Self::InvalidRequest => write!(formatter, "native artifact request is invalid"),
            Self::Target => write!(formatter, "native artifact staging failed"),
            Self::Write(error) => {
                write!(formatter, "native artifact response write failed: {error}")
            }
        }
    }
}

impl Error for UnixNativeArtifactServerError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Bind(error)
            | Self::SetSocketPermissions(error)
            | Self::Accept(error)
            | Self::ConfigureConnection(error)
            | Self::PeerCredentials(error)
            | Self::Read(error)
            | Self::Write(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    type StagedRequest = (InstallationId, String, String, String, Vec<u8>);

    #[derive(Default)]
    struct RecordingTarget {
        staged: Mutex<Vec<StagedRequest>>,
    }

    impl NativeArtifactTarget for Arc<RecordingTarget> {
        type Error = io::Error;

        fn stage_artifact(
            &self,
            installation_id: &InstallationId,
            artifact_path: &str,
            abi: &str,
            sha256: &str,
            bytes: &[u8],
        ) -> Result<StagedNativeArtifact, Self::Error> {
            self.staged.lock().unwrap().push((
                *installation_id,
                artifact_path.to_owned(),
                abi.to_owned(),
                sha256.to_owned(),
                bytes.to_vec(),
            ));
            Ok(StagedNativeArtifact::new(
                "/staged/artifact",
                sha256,
                abi,
                bytes.len() as u64,
            ))
        }
    }

    #[test]
    fn exchanges_an_artifact_between_client_and_server() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("native.sock");
        let target = Arc::new(RecordingTarget::default());
        let server = UnixNativeArtifactServer::bind(
            UnixNativeArtifactServerConfig::new(&socket, unsafe { libc::geteuid() }).unwrap(),
            target.clone(),
        )
        .unwrap();

        let package = directory.path().join("package");
        fs::create_dir_all(package.join("runtime")).unwrap();
        fs::write(package.join("runtime/helper"), b"binary").unwrap();
        let artifact = NativeArtifact::new(
            rumahl_core::PackagePath::parse("runtime/helper").unwrap(),
            "x86_64-unknown-linux-gnu",
        )
        .unwrap();
        let importer = UnixNativeArtifactImporter::new(
            UnixNativeArtifactImporterConfig::new(&socket, unsafe { libc::geteuid() }).unwrap(),
        );
        let installation = InstallationId::new();
        let thread = std::thread::spawn(move || server.serve_once());
        let staged = importer
            .stage_artifact(&installation, &package, &artifact)
            .unwrap();
        assert_eq!(staged.bytes(), 6);
        thread.join().unwrap().unwrap();
        let recorded = target.staged.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].0, installation);
        assert_eq!(recorded[0].1, "runtime/helper");
        assert_eq!(recorded[0].2, "x86_64-unknown-linux-gnu");
        assert_eq!(recorded[0].4, b"binary");
    }

    #[test]
    fn rejects_wrong_peer_uid() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("native.sock");
        let server = UnixNativeArtifactServer::bind(
            UnixNativeArtifactServerConfig::new(&socket, unsafe { libc::geteuid() + 1 }).unwrap(),
            Arc::new(RecordingTarget::default()),
        )
        .unwrap();
        let client = UnixStream::connect(&socket).unwrap();
        let thread = std::thread::spawn(move || server.serve_once());
        let mut response = [0_u8; 5];
        let mut client = client;
        client.read_exact(&mut response).unwrap();
        assert_eq!(&response[..4], PROTOCOL_MAGIC);
        assert_eq!(response[4], STATUS_REJECTED);
        assert!(thread.join().unwrap().is_err());
    }
}
