use std::error::Error;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use rumahl_core::{
    AppRuntimeInstallationState, InstallationId, NetworkEgress, PackagePath,
    RuntimeEntrypointTarget, RuntimeKind,
};
use sha2::{Digest, Sha256};

use crate::{
    RuntimeControlTarget, RuntimeControlTargetOutcome, RuntimeEndpointAddress,
    RuntimeInstallationSpec,
};

mod docker_service_stack;

const DEFAULT_COMMAND_TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_STOP_TIMEOUT_SECONDS: u8 = 10;
const DEFAULT_ENDPOINT_READINESS_TIMEOUT: Duration = Duration::from_secs(30);
const ENDPOINT_PROBE_TIMEOUT: Duration = Duration::from_secs(1);
const WAIT_INTERVAL: Duration = Duration::from_millis(10);
const READINESS_INTERVAL: Duration = Duration::from_millis(100);
const MAX_COMMAND_OUTPUT: usize = 64 * 1024;
const CONTAINER_NAME_PREFIX: &str = "rumahl-app-";
const MANAGED_LABEL: &str = "com.rumahl.managed";
const INSTALLATION_LABEL: &str = "com.rumahl.installation";
const INSTANCE_LABEL: &str = "com.rumahl.supervisor";
const SPEC_LABEL: &str = "com.rumahl.runtime-spec";
const IMAGE_LABEL: &str = "com.rumahl.image-id";
const SERVICE_LABEL: &str = "com.rumahl.service";
const NETWORK_LABEL: &str = "com.rumahl.network";
/// Outbound reach of the installation. The host-config broker reads this label
/// from running containers and installs the matching firewall rule.
const NETWORK_MODE_LABEL: &str = "com.rumahl.network.mode";
const ENDPOINT_PORT_LABEL: &str = "com.rumahl.endpoint-port";
const MAX_NETWORK_PREFIX_LENGTH: usize = 24;
const SECRET_MOUNT_PATH: &str = "/run/rumahl/secrets";
/// Where the platform-owned app channel socket directory is mounted.
const CHANNEL_MOUNT_PATH: &str = "/run/rumahl/channel";
/// Where an app's private data directory is mounted inside its container.
const DATA_MOUNT_PATH: &str = "/data";
const SECRET_DIRECTORY: &str = "secrets";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerImageReference(String);

/// Where the runtime gets a container image from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerImageSource<'a> {
    /// A digest-pinned image inside the signed package payload.
    Artifact(&'a PackagePath),
    /// A registry image pinned by digest in the signed manifest.
    Service(&'a rumahl_core::ContainerService),
}

impl ContainerImageSource<'_> {
    pub fn key(&self) -> String {
        match self {
            Self::Artifact(path) => format!("artifact:{}", path.as_str()),
            Self::Service(service) => format!("service:{}", service.id().as_str()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockerImageReferenceError {
    Empty,
    TooLong,
    Mutable,
    InvalidCharacter,
    InvalidDigest,
}

pub trait DockerImageResolver {
    type Error: Error + Send + Sync + 'static;

    /// Resolves a signed image source to an immutable local image.
    ///
    /// Implementations own registry pulling and package verification. The
    /// returned reference must contain a SHA-256 digest; tags are deliberately
    /// rejected.
    fn resolve_image(
        &self,
        spec: &RuntimeInstallationSpec,
        source: ContainerImageSource<'_>,
    ) -> Result<DockerImageReference, Self::Error>;
}

#[derive(Debug, Clone)]
pub struct DockerRuntimeTargetConfig {
    executable: PathBuf,
    runtime_root: PathBuf,
    network: String,
    supervisor_instance: String,
    command_timeout: Duration,
    stop_timeout_seconds: u8,
    /// Root under which app data directories may be mounted; `None` mounts no
    /// storage at all.
    apps_root: Option<PathBuf>,
    /// UID app containers run as; the data mount is owned by it. `None` keeps
    /// the unprivileged `65534`.
    app_user: Option<u32>,
    /// Directory holding the app channel socket; mounted read-only at
    /// `/run/rumahl/channel` so always-on apps can connect.
    channel_dir: Option<PathBuf>,
    /// How long activation waits for a declared HTTP endpoint to answer.
    endpoint_readiness_timeout: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockerRuntimeTargetConfigError {
    ExecutableMustBeAbsolute,
    RuntimeRootMustBeAbsolute,
    RuntimeRootCannotContainComma,
    InvalidNetwork,
    InvalidSupervisorInstance,
    ZeroCommandTimeout,
    InvalidStopTimeout,
    AppsRootMustBeAbsolute,
    InvalidAppUser,
    ChannelDirMustBeAbsolute,
    ZeroEndpointReadinessTimeout,
}

#[derive(Debug, Clone)]
pub struct DockerRuntimeTarget<R> {
    config: DockerRuntimeTargetConfig,
    image_resolver: R,
}

#[derive(Debug)]
pub enum DockerRuntimeTargetError<E> {
    InvalidRuntimeSpec,
    ImageResolution(E),
    RuntimeRoot(io::Error),
    RuntimeRootIsNotDirectory,
    RuntimeRootOwnerMismatch {
        expected: u32,
        actual: u32,
    },
    RuntimeRootPermissions(u32),
    Namespace(io::Error),
    NamespaceIsNotDirectory,
    NamespaceOwnerMismatch {
        expected: u32,
        actual: u32,
    },
    NamespacePermissions(u32),
    Spawn(io::Error),
    Read(io::Error),
    Wait(io::Error),
    Terminate(io::Error),
    ReaderPanicked,
    TimedOut(&'static str),
    CommandFailed {
        operation: &'static str,
        status: Option<i32>,
    },
    OutputTooLarge(&'static str),
    InvalidOutput(&'static str),
    /// The container started but its declared endpoint never answered.
    EndpointNotReady,
    /// A service data directory or secret could not be prepared.
    ServiceStorage(io::Error),
    /// A per-installation secret is malformed.
    ServiceSecretInvalid,
    /// More than one service container claims the app endpoint.
    ServiceEndpointAmbiguous,
    /// A shared service provider still has consumers and cannot be removed.
    SharedServiceInUse,
    /// A shared service could not provision an isolated database or keyspace.
    SharedServiceProvisioning,
}

#[derive(Debug)]
struct CommandOutput {
    status: ExitStatus,
    stdout: Vec<u8>,
    overflowed: bool,
}

impl DockerImageReference {
    pub const MAX_LENGTH: usize = 512;

    pub fn parse(value: impl Into<String>) -> Result<Self, DockerImageReferenceError> {
        let value = value.into();
        if value.is_empty() {
            return Err(DockerImageReferenceError::Empty);
        }
        if value.len() > Self::MAX_LENGTH {
            return Err(DockerImageReferenceError::TooLong);
        }
        if !value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'/' | b':' | b'@')
        }) {
            return Err(DockerImageReferenceError::InvalidCharacter);
        }

        let digest = if let Some((name, digest)) = value.rsplit_once("@sha256:") {
            if name.is_empty() || name.contains('@') {
                return Err(DockerImageReferenceError::Mutable);
            }
            digest
        } else if let Some(digest) = value.strip_prefix("sha256:") {
            digest
        } else {
            return Err(DockerImageReferenceError::Mutable);
        };
        if digest.len() != 64
            || !digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        {
            return Err(DockerImageReferenceError::InvalidDigest);
        }

        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for DockerImageReference {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for DockerImageReference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl DockerRuntimeTargetConfig {
    pub fn new(
        executable: impl Into<PathBuf>,
        runtime_root: impl Into<PathBuf>,
        network: impl Into<String>,
        supervisor_instance: impl Into<String>,
    ) -> Result<Self, DockerRuntimeTargetConfigError> {
        Self::with_timeouts(
            executable,
            runtime_root,
            network,
            supervisor_instance,
            DEFAULT_COMMAND_TIMEOUT,
            DEFAULT_STOP_TIMEOUT_SECONDS,
        )
    }

    /// Mounts each container app's data directory from this root and runs the
    /// container as `app_user`, so the mount is owned by the same account the
    /// platform service uses to measure it.
    pub fn with_app_storage(
        mut self,
        apps_root: impl Into<PathBuf>,
        app_user: u32,
    ) -> Result<Self, DockerRuntimeTargetConfigError> {
        let apps_root = apps_root.into();
        if !apps_root.is_absolute() {
            return Err(DockerRuntimeTargetConfigError::AppsRootMustBeAbsolute);
        }
        // Root inside the container would defeat the sandbox.
        if app_user == 0 {
            return Err(DockerRuntimeTargetConfigError::InvalidAppUser);
        }
        self.apps_root = Some(apps_root);
        self.app_user = Some(app_user);
        Ok(self)
    }

    /// Mounts the platform's channel socket directory into app containers.
    /// The path may not exist yet at boot; the mount is then omitted.
    pub fn with_channel_dir(
        mut self,
        channel_dir: impl Into<PathBuf>,
    ) -> Result<Self, DockerRuntimeTargetConfigError> {
        let channel_dir = channel_dir.into();
        if !channel_dir.is_absolute() {
            return Err(DockerRuntimeTargetConfigError::ChannelDirMustBeAbsolute);
        }
        self.channel_dir = Some(channel_dir);
        Ok(self)
    }

    /// Overrides the readiness budget. Tests use short values; production
    /// keeps enough time for cold starts of real images.
    pub fn with_endpoint_readiness_timeout(
        mut self,
        timeout: Duration,
    ) -> Result<Self, DockerRuntimeTargetConfigError> {
        if timeout.is_zero() {
            return Err(DockerRuntimeTargetConfigError::ZeroEndpointReadinessTimeout);
        }
        self.endpoint_readiness_timeout = timeout;
        Ok(self)
    }

    pub fn apps_root(&self) -> Option<&Path> {
        self.apps_root.as_deref()
    }

    pub fn channel_dir(&self) -> Option<&Path> {
        self.channel_dir.as_deref()
    }

    pub fn app_user(&self) -> Option<u32> {
        self.app_user
    }

    pub fn with_timeouts(
        executable: impl Into<PathBuf>,
        runtime_root: impl Into<PathBuf>,
        network: impl Into<String>,
        supervisor_instance: impl Into<String>,
        command_timeout: Duration,
        stop_timeout_seconds: u8,
    ) -> Result<Self, DockerRuntimeTargetConfigError> {
        let executable = executable.into();
        let runtime_root = runtime_root.into();
        let network = network.into();
        let supervisor_instance = supervisor_instance.into();
        if !executable.is_absolute() {
            return Err(DockerRuntimeTargetConfigError::ExecutableMustBeAbsolute);
        }
        if !runtime_root.is_absolute() {
            return Err(DockerRuntimeTargetConfigError::RuntimeRootMustBeAbsolute);
        }
        if runtime_root
            .as_os_str()
            .to_str()
            .is_none_or(|value| value.contains(','))
        {
            return Err(DockerRuntimeTargetConfigError::RuntimeRootCannotContainComma);
        }
        if !valid_name(&network, MAX_NETWORK_PREFIX_LENGTH) {
            return Err(DockerRuntimeTargetConfigError::InvalidNetwork);
        }
        if !valid_name(&supervisor_instance, 64) {
            return Err(DockerRuntimeTargetConfigError::InvalidSupervisorInstance);
        }
        if command_timeout.is_zero() {
            return Err(DockerRuntimeTargetConfigError::ZeroCommandTimeout);
        }
        if !(1..=60).contains(&stop_timeout_seconds) {
            return Err(DockerRuntimeTargetConfigError::InvalidStopTimeout);
        }

        Ok(Self {
            executable,
            runtime_root,
            network,
            supervisor_instance,
            command_timeout,
            stop_timeout_seconds,
            apps_root: None,
            app_user: None,
            channel_dir: None,
            endpoint_readiness_timeout: DEFAULT_ENDPOINT_READINESS_TIMEOUT,
        })
    }

    pub fn executable(&self) -> &Path {
        &self.executable
    }

    pub fn runtime_root(&self) -> &Path {
        &self.runtime_root
    }

    pub fn network(&self) -> &str {
        &self.network
    }

    pub fn supervisor_instance(&self) -> &str {
        &self.supervisor_instance
    }

    pub fn command_timeout(&self) -> Duration {
        self.command_timeout
    }

    pub fn stop_timeout_seconds(&self) -> u8 {
        self.stop_timeout_seconds
    }

    pub fn endpoint_readiness_timeout(&self) -> Duration {
        self.endpoint_readiness_timeout
    }

    /// Per-installation Docker network derived from the configured prefix.
    pub fn network_name(&self, installation_id: &InstallationId) -> String {
        format!("{}-{}", self.network, installation_id)
    }
}

impl<R> DockerRuntimeTarget<R>
where
    R: DockerImageResolver,
{
    pub fn new(config: DockerRuntimeTargetConfig, image_resolver: R) -> Self {
        Self {
            config,
            image_resolver,
        }
    }

    pub fn config(&self) -> &DockerRuntimeTargetConfig {
        &self.config
    }

    pub fn image_resolver(&self) -> &R {
        &self.image_resolver
    }

    pub fn probe(&self) -> Result<(), DockerRuntimeTargetError<R::Error>> {
        self.validate_runtime_root()?;
        self.run_checked(
            "daemon probe",
            ["version", "--format", "{{.Server.Version}}"],
        )?;
        self.run_checked(
            "network probe",
            [
                "network",
                "inspect",
                "--format",
                "{{.Id}}",
                self.config.network.as_str(),
            ],
        )?;
        Ok(())
    }

    fn run_checked<I, S>(
        &self,
        operation: &'static str,
        arguments: I,
    ) -> Result<String, DockerRuntimeTargetError<R::Error>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let output = run_command(
            &self.config.executable,
            arguments,
            self.config.command_timeout,
            operation,
        )?;
        if !output.status.success() {
            return Err(DockerRuntimeTargetError::CommandFailed {
                operation,
                status: output.status.code(),
            });
        }
        if output.overflowed {
            return Err(DockerRuntimeTargetError::OutputTooLarge(operation));
        }
        String::from_utf8(output.stdout)
            .map(|value| value.trim().to_owned())
            .map_err(|_| DockerRuntimeTargetError::InvalidOutput(operation))
    }

    fn validate_runtime_root(&self) -> Result<(), DockerRuntimeTargetError<R::Error>> {
        let metadata = fs::symlink_metadata(&self.config.runtime_root)
            .map_err(DockerRuntimeTargetError::RuntimeRoot)?;
        if !metadata.file_type().is_dir() || metadata.file_type().is_symlink() {
            return Err(DockerRuntimeTargetError::RuntimeRootIsNotDirectory);
        }
        let expected = current_uid();
        if metadata.uid() != expected {
            return Err(DockerRuntimeTargetError::RuntimeRootOwnerMismatch {
                expected,
                actual: metadata.uid(),
            });
        }
        let mode = metadata.mode() & 0o777;
        if mode & 0o022 != 0 {
            return Err(DockerRuntimeTargetError::RuntimeRootPermissions(mode));
        }
        Ok(())
    }

    fn ensure_namespace(
        &self,
        installation_id: &InstallationId,
    ) -> Result<(PathBuf, bool), DockerRuntimeTargetError<R::Error>> {
        self.validate_runtime_root()?;
        let path = self.config.runtime_root.join(installation_id.to_string());
        let created = match fs::create_dir(&path) {
            Ok(()) => true,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => false,
            Err(error) => return Err(DockerRuntimeTargetError::Namespace(error)),
        };
        let metadata = fs::symlink_metadata(&path).map_err(DockerRuntimeTargetError::Namespace)?;
        if !metadata.file_type().is_dir() || metadata.file_type().is_symlink() {
            return Err(DockerRuntimeTargetError::NamespaceIsNotDirectory);
        }
        let expected = current_uid();
        if metadata.uid() != expected {
            return Err(DockerRuntimeTargetError::NamespaceOwnerMismatch {
                expected,
                actual: metadata.uid(),
            });
        }
        let mode = metadata.mode() & 0o777;
        if !created && mode & 0o022 != 0 {
            return Err(DockerRuntimeTargetError::NamespacePermissions(mode));
        }
        if created {
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700))
                .map_err(DockerRuntimeTargetError::Namespace)?;
        }
        let secret_path = path.join(SECRET_DIRECTORY);
        match fs::create_dir(&secret_path) {
            Ok(()) => fs::set_permissions(&secret_path, fs::Permissions::from_mode(0o755))
                .map_err(DockerRuntimeTargetError::Namespace)?,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let metadata = fs::symlink_metadata(&secret_path)
                    .map_err(DockerRuntimeTargetError::Namespace)?;
                if !metadata.file_type().is_dir()
                    || metadata.file_type().is_symlink()
                    || metadata.uid() != expected
                    || metadata.mode() & 0o022 != 0
                {
                    return Err(DockerRuntimeTargetError::NamespaceIsNotDirectory);
                }
            }
            Err(error) => return Err(DockerRuntimeTargetError::Namespace(error)),
        }
        Ok((path, created))
    }

    fn find_container(
        &self,
        installation_id: &InstallationId,
    ) -> Result<Option<String>, DockerRuntimeTargetError<R::Error>> {
        let expected_name = container_name(installation_id);
        let name_filter = format!("name=^/{expected_name}$");
        let output = self.run_checked(
            "container lookup",
            [
                "container",
                "ls",
                "--all",
                "--filter",
                name_filter.as_str(),
                "--format",
                "{{.Names}}",
            ],
        )?;
        let names = output
            .lines()
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>();
        match names.as_slice() {
            [] => Ok(None),
            [name] if *name == expected_name => Ok(Some((*name).to_owned())),
            _ => Err(DockerRuntimeTargetError::InvalidOutput("container lookup")),
        }
    }

    fn inspect_label(
        &self,
        name: &str,
        label: &'static str,
    ) -> Result<String, DockerRuntimeTargetError<R::Error>> {
        let format = format!("{{{{index .Config.Labels \"{label}\"}}}}");
        self.run_checked(
            "container label inspection",
            ["container", "inspect", "--format", format.as_str(), name],
        )
    }

    fn container_state(
        &self,
        installation_id: &InstallationId,
    ) -> Result<AppRuntimeInstallationState, DockerRuntimeTargetError<R::Error>> {
        let Some(name) = self.find_container(installation_id)? else {
            return Ok(AppRuntimeInstallationState::Absent);
        };
        if !self.container_is_owned(&name, installation_id)? {
            return Err(DockerRuntimeTargetError::InvalidOutput(
                "container ownership",
            ));
        }
        let state = self.run_checked(
            "container state",
            [
                "container",
                "inspect",
                "--format",
                "{{.State.Status}}",
                name.as_str(),
            ],
        )?;
        match state.as_str() {
            "running" | "paused" | "restarting" => Ok(AppRuntimeInstallationState::Active),
            "created" | "exited" => Ok(AppRuntimeInstallationState::Prepared),
            _ => Err(DockerRuntimeTargetError::InvalidOutput("container state")),
        }
    }

    fn matching_container(
        &self,
        installation_id: &InstallationId,
        spec_fingerprint: &str,
    ) -> Result<Option<String>, DockerRuntimeTargetError<R::Error>> {
        let Some(name) = self.find_container(installation_id)? else {
            return Ok(None);
        };
        let configured_image = self.run_checked(
            "container image inspection",
            [
                "container",
                "inspect",
                "--format",
                "{{.Image}}",
                name.as_str(),
            ],
        )?;
        if !self.container_is_owned(&name, installation_id)?
            || self.inspect_label(&name, SPEC_LABEL)? != spec_fingerprint
            || self.inspect_label(&name, IMAGE_LABEL)? != configured_image
        {
            return Ok(Some(String::new()));
        }
        Ok(Some(name))
    }

    fn container_is_owned(
        &self,
        name: &str,
        installation_id: &InstallationId,
    ) -> Result<bool, DockerRuntimeTargetError<R::Error>> {
        Ok(self.inspect_label(name, MANAGED_LABEL)? == "true"
            && self.inspect_label(name, INSTALLATION_LABEL)? == installation_id.to_string()
            && self.inspect_label(name, INSTANCE_LABEL)? == self.config.supervisor_instance)
    }
}

impl<R: DockerImageResolver> DockerRuntimeTarget<R> {
    /// Validates and formats the app data mount. The path must exist, be a
    /// plain directory, stay inside the configured apps root and contain no
    /// characters that could inject extra mount options.
    fn data_mount(
        &self,
        spec: &RuntimeInstallationSpec,
    ) -> Result<Option<String>, DockerRuntimeTargetError<R::Error>> {
        let Some(data_dir) = spec.data_dir() else {
            return Ok(None);
        };
        // A deployment that did not enable app storage keeps running without
        // a /data mount instead of refusing every container app.
        let Some(apps_root) = self.config.apps_root.as_ref() else {
            return Ok(None);
        };
        let root = apps_root
            .canonicalize()
            .map_err(|_| DockerRuntimeTargetError::InvalidRuntimeSpec)?;
        let canonical = data_dir
            .canonicalize()
            .map_err(|_| DockerRuntimeTargetError::InvalidRuntimeSpec)?;
        if !canonical.starts_with(&root) {
            return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
        }
        let meta = fs::symlink_metadata(&canonical)
            .map_err(|_| DockerRuntimeTargetError::InvalidRuntimeSpec)?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
        }
        let path = canonical.to_string_lossy();
        if path.contains(',') || path.contains('\n') {
            return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
        }
        Ok(Some(format!(
            "type=bind,src={path},dst={DATA_MOUNT_PATH},bind-propagation=rprivate"
        )))
    }

    /// Validates and formats the channel socket mount. A missing directory
    /// means the platform listener is not up yet: the app starts without a
    /// channel instead of the container failing.
    fn channel_mount(&self) -> Result<Option<String>, DockerRuntimeTargetError<R::Error>> {
        let Some(directory) = self.config.channel_dir.as_ref() else {
            return Ok(None);
        };
        // Check the configured path itself before resolving it: a symlink must
        // never decide which host directory an app container gets.
        let meta = match fs::symlink_metadata(directory) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(DockerRuntimeTargetError::Namespace(error)),
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
        }
        let canonical = directory
            .canonicalize()
            .map_err(|_| DockerRuntimeTargetError::InvalidRuntimeSpec)?;
        let path = canonical.to_string_lossy();
        if path.contains(',') || path.contains('\n') {
            return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
        }
        Ok(Some(format!(
            "type=bind,src={path},dst={CHANNEL_MOUNT_PATH},readonly,bind-propagation=rprivate"
        )))
    }

    /// The container user: the platform account when app storage is mounted
    /// (so the mount is writable), otherwise the unprivileged `65534`.
    fn container_user(&self) -> String {
        match self.config.app_user {
            Some(uid) => uid.to_string(),
            None => "65534:65534".to_owned(),
        }
    }

    /// Waits until the declared endpoint answers on the container's private
    /// bridge address. An app without an endpoint is ready as soon as Docker
    /// reports it running.
    fn wait_for_endpoint(
        &self,
        spec: &RuntimeInstallationSpec,
        network: &str,
    ) -> Result<(), DockerRuntimeTargetError<R::Error>> {
        let Some((_, http)) = spec.runtime().container_http_endpoint() else {
            return Ok(());
        };
        let port = http.port();
        let deadline = Instant::now() + self.config.endpoint_readiness_timeout;
        loop {
            if let Some(host) = self.container_ip(spec.identity().installation_id(), network)?
                && endpoint_answers(host, port, http.health_path())
            {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(DockerRuntimeTargetError::EndpointNotReady);
            }
            thread::sleep(READINESS_INTERVAL);
        }
    }

    /// Reads the container's address on its per-app network. Docker only
    /// assigns this after the container exists; a stopped container keeps it.
    fn container_ip(
        &self,
        installation_id: &InstallationId,
        network: &str,
    ) -> Result<Option<Ipv4Addr>, DockerRuntimeTargetError<R::Error>> {
        let name = container_name(installation_id);
        let format = format!("{{{{(index .NetworkSettings.Networks \"{network}\").IPAddress}}}}");
        let output = self.run_checked(
            "container address inspection",
            [
                "container",
                "inspect",
                "--format",
                format.as_str(),
                name.as_str(),
            ],
        )?;
        let output = output.trim();
        if output.is_empty() {
            return Ok(None);
        }
        let host = output
            .parse::<Ipv4Addr>()
            .map_err(|_| DockerRuntimeTargetError::InvalidOutput("container address inspection"))?;
        Ok(Some(host))
    }

    /// Creates the installation's own bridge network. Apps without a network
    /// permission get an internal network with no default route. Scoped reach
    /// is enforced by the host firewall, not by the bridge flags.
    fn ensure_network(
        &self,
        installation_id: &InstallationId,
        mode: NetworkEgress,
    ) -> Result<(String, bool), DockerRuntimeTargetError<R::Error>> {
        let name = self.config.network_name(installation_id);
        let filter = format!("name=^{name}$");
        let output = self.run_checked(
            "network lookup",
            [
                "network",
                "ls",
                "--filter",
                filter.as_str(),
                "--format",
                "{{.Name}}",
            ],
        )?;
        let names: Vec<&str> = output.lines().filter(|line| !line.is_empty()).collect();
        match names.as_slice() {
            [] => {
                let mut arguments = vec![
                    "network".to_owned(),
                    "create".to_owned(),
                    "--label".to_owned(),
                    format!("{MANAGED_LABEL}=true"),
                    "--label".to_owned(),
                    format!("{INSTALLATION_LABEL}={installation_id}"),
                    "--opt".to_owned(),
                    "com.docker.network.bridge.enable_icc=false".to_owned(),
                    "--label".to_owned(),
                    format!("{NETWORK_MODE_LABEL}={}", mode.as_str()),
                ];
                if !mode.allows_egress() {
                    arguments.push("--internal".to_owned());
                }
                arguments.push(name.clone());
                self.run_checked("network create", &arguments)?;
                Ok((name, true))
            }
            [existing] if *existing == name => {
                // Never attach to a lookalike network: it must be ours, belong
                // to this installation and have the exact egress mode.
                let format = format!(
                    "{{{{.Internal}}}}|{{{{index .Labels \"{MANAGED_LABEL}\"}}}}|{{{{index .Labels \"{INSTALLATION_LABEL}\"}}}}"
                );
                let metadata = self.run_checked(
                    "network inspection",
                    [
                        "network",
                        "inspect",
                        "--format",
                        format.as_str(),
                        name.as_str(),
                    ],
                )?;
                let mut fields = metadata.trim().split('|');
                let internal = fields.next().unwrap_or("");
                let managed = fields.next().unwrap_or("");
                let owner = fields.next().unwrap_or("");
                if internal
                    != if mode.allows_egress() {
                        "false"
                    } else {
                        "true"
                    }
                    || managed != "true"
                    || owner != installation_id.to_string()
                {
                    return Err(DockerRuntimeTargetError::InvalidOutput(
                        "network inspection",
                    ));
                }
                Ok((name, false))
            }
            _ => Err(DockerRuntimeTargetError::InvalidOutput("network lookup")),
        }
    }
}

/// A TCP connect proves a plain endpoint is listening; a declared health path
/// additionally has to return a non-error HTTP status.
fn endpoint_answers(host: Ipv4Addr, port: u16, health_path: Option<&str>) -> bool {
    let address = SocketAddr::from((host, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&address, ENDPOINT_PROBE_TIMEOUT) else {
        return false;
    };
    let Some(path) = health_path else {
        return true;
    };
    let _ = stream.set_read_timeout(Some(ENDPOINT_PROBE_TIMEOUT));
    let _ = stream.set_write_timeout(Some(ENDPOINT_PROBE_TIMEOUT));
    let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut status = [0_u8; 64];
    let Ok(read) = stream.read(&mut status) else {
        return false;
    };
    let Ok(line) = std::str::from_utf8(&status[..read]) else {
        return false;
    };
    let mut parts = line.split_whitespace();
    let Some(version) = parts.next() else {
        return false;
    };
    let Some(code) = parts.next().and_then(|value| value.parse::<u16>().ok()) else {
        return false;
    };
    version.starts_with("HTTP/1.") && (200..400).contains(&code)
}

impl<R> RuntimeControlTarget for DockerRuntimeTarget<R>
where
    R: DockerImageResolver,
{
    type Error = DockerRuntimeTargetError<R::Error>;

    fn prepare(
        &self,
        spec: RuntimeInstallationSpec,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        if spec.runtime().has_services() {
            return self.prepare_stack(&spec);
        }
        let (fingerprint, sources) = spec_fingerprint_and_sources(&spec)?;
        let source = *sources
            .first()
            .ok_or(DockerRuntimeTargetError::InvalidRuntimeSpec)?;
        let installation_id = spec.identity().installation_id();
        if let Some(name) = self.matching_container(installation_id, &fingerprint)? {
            if name.is_empty() {
                return Ok(RuntimeControlTargetOutcome::Conflict);
            }
            return Ok(RuntimeControlTargetOutcome::Accepted {
                state: self.container_state(installation_id)?,
                changed: false,
            });
        }

        // Storage is validated before anything is created: an app whose data
        // directory is missing or escapes the apps root never gets a container.
        let data_mount = self.data_mount(&spec)?;
        let channel_mount = self.channel_mount()?;
        let image = self
            .image_resolver
            .resolve_image(&spec, source)
            .map_err(DockerRuntimeTargetError::ImageResolution)?;
        let image_id = self.run_checked(
            "image inspection",
            ["image", "inspect", "--format", "{{.Id}}", image.as_str()],
        )?;
        validate_image_id(&image_id)?;

        let (network, network_created) = self.ensure_network(installation_id, spec.network())?;
        let (namespace, namespace_created) = self.ensure_namespace(installation_id)?;
        let name = container_name(installation_id);
        let endpoint_port = spec
            .runtime()
            .container_http_endpoint()
            .map(|(_, http)| http.port());
        let managed_label = format!("{MANAGED_LABEL}=true");
        let installation_label = format!("{INSTALLATION_LABEL}={installation_id}");
        let instance_label = format!("{INSTANCE_LABEL}={}", self.config.supervisor_instance);
        let spec_label = format!("{SPEC_LABEL}={fingerprint}");
        let image_label = format!("{IMAGE_LABEL}={image_id}");
        let network_label = format!("{NETWORK_LABEL}={network}");
        let network_mode_label = format!("{NETWORK_MODE_LABEL}={}", spec.network().as_str());
        let mount = format!(
            "type=bind,src={},dst={SECRET_MOUNT_PATH},readonly,bind-propagation=rprivate",
            namespace.join(SECRET_DIRECTORY).display()
        );
        let stop_timeout = self.config.stop_timeout_seconds.to_string();
        let user = self.container_user();
        let mut arguments: Vec<String> = vec![
            "container".to_owned(),
            "create".to_owned(),
            "--name".to_owned(),
            name.clone(),
            "--label".to_owned(),
            managed_label,
            "--label".to_owned(),
            installation_label,
            "--label".to_owned(),
            instance_label,
            "--label".to_owned(),
            spec_label,
            "--label".to_owned(),
            image_label,
            "--label".to_owned(),
            network_label,
            "--label".to_owned(),
            network_mode_label,
            "--read-only".to_owned(),
            "--network".to_owned(),
            network.clone(),
            "--cap-drop".to_owned(),
            "ALL".to_owned(),
            "--security-opt".to_owned(),
            "no-new-privileges=true".to_owned(),
            "--pids-limit".to_owned(),
            "128".to_owned(),
            "--memory".to_owned(),
            "256m".to_owned(),
            "--stop-timeout".to_owned(),
            stop_timeout,
            "--tmpfs".to_owned(),
            "/tmp:rw,noexec,nosuid,nodev,size=32m,mode=1777".to_owned(),
            "--user".to_owned(),
            user,
            "--mount".to_owned(),
            mount,
        ];
        if spec.always_on() {
            // Restart crash-looping services, but `docker stop` remains an
            // explicit stop that Docker does not undo.
            arguments.push("--restart".to_owned());
            arguments.push("unless-stopped".to_owned());
        }
        if let Some(port) = endpoint_port {
            arguments.push("--label".to_owned());
            arguments.push(format!("{ENDPOINT_PORT_LABEL}={port}"));
        }
        if let Some(channel_mount) = channel_mount {
            arguments.push("--mount".to_owned());
            arguments.push(channel_mount);
        }
        if let Some(data_mount) = data_mount {
            arguments.push("--mount".to_owned());
            arguments.push(data_mount);
        }
        arguments.push(image.as_str().to_owned());
        let result = self.run_checked("container create", &arguments);
        if result.is_err() {
            if namespace_created {
                let _ = fs::remove_dir(namespace.join(SECRET_DIRECTORY));
                let _ = fs::remove_dir(&namespace);
            }
            if network_created {
                let _ = self.run_checked("network removal", ["network", "rm", network.as_str()]);
            }
        }
        result?;

        Ok(RuntimeControlTargetOutcome::Accepted {
            state: AppRuntimeInstallationState::Prepared,
            changed: true,
        })
    }

    fn activate(
        &self,
        spec: RuntimeInstallationSpec,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        if spec.runtime().has_services() {
            return self.activate_stack(&spec);
        }
        let (fingerprint, _) = spec_fingerprint_and_sources(&spec)?;
        let installation_id = spec.identity().installation_id();
        let Some(name) = self.matching_container(installation_id, &fingerprint)? else {
            return Ok(RuntimeControlTargetOutcome::Rejected);
        };
        if name.is_empty() {
            return Ok(RuntimeControlTargetOutcome::Conflict);
        }
        if self.container_state(installation_id)? == AppRuntimeInstallationState::Active {
            return Ok(RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Active,
                changed: false,
            });
        }
        self.run_checked("container start", ["container", "start", name.as_str()])?;
        if self.container_state(installation_id)? != AppRuntimeInstallationState::Active {
            return Ok(RuntimeControlTargetOutcome::Rejected);
        }
        let network = self.config.network_name(installation_id);
        if let Err(error) = self.wait_for_endpoint(&spec, &network) {
            // Do not leave a container running that the OS cannot route to.
            let _ = self.deactivate(*installation_id);
            return Err(error);
        }
        Ok(RuntimeControlTargetOutcome::Accepted {
            state: AppRuntimeInstallationState::Active,
            changed: true,
        })
    }

    fn installation_state(
        &self,
        installation_id: InstallationId,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        Ok(RuntimeControlTargetOutcome::Accepted {
            state: self.stack_state(&installation_id)?,
            changed: false,
        })
    }

    fn endpoint(
        &self,
        installation_id: InstallationId,
    ) -> Result<Option<RuntimeEndpointAddress>, Self::Error> {
        if self.stack_state(&installation_id)? != AppRuntimeInstallationState::Active {
            return Ok(None);
        }
        self.managed_endpoint(&installation_id)
    }

    fn deactivate(
        &self,
        installation_id: InstallationId,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        let state = self.stack_state(&installation_id)?;
        if state != AppRuntimeInstallationState::Active {
            return Ok(RuntimeControlTargetOutcome::Accepted {
                state,
                changed: false,
            });
        }
        let changed = self.stop_managed(&installation_id)?;
        if self.stack_state(&installation_id)? == AppRuntimeInstallationState::Active {
            return Ok(RuntimeControlTargetOutcome::Rejected);
        }
        Ok(RuntimeControlTargetOutcome::Accepted {
            state: AppRuntimeInstallationState::Prepared,
            changed,
        })
    }

    fn remove(
        &self,
        installation_id: InstallationId,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        match self.stack_state(&installation_id)? {
            AppRuntimeInstallationState::Active => {
                return Ok(RuntimeControlTargetOutcome::Rejected);
            }
            AppRuntimeInstallationState::Absent => {
                let network = self.config.network_name(&installation_id);
                let _ = self.run_checked("network removal", ["network", "rm", network.as_str()]);
                remove_namespace_if_empty::<R::Error>(
                    &self.config.runtime_root.join(installation_id.to_string()),
                )?;
                return Ok(RuntimeControlTargetOutcome::Accepted {
                    state: AppRuntimeInstallationState::Absent,
                    changed: false,
                });
            }
            AppRuntimeInstallationState::Prepared => {}
        }
        let changed = self.remove_managed(&installation_id)?;
        if !changed {
            return Ok(RuntimeControlTargetOutcome::Rejected);
        }
        Ok(RuntimeControlTargetOutcome::Accepted {
            state: AppRuntimeInstallationState::Absent,
            changed: true,
        })
    }
}

fn run_command<I, S, E>(
    executable: &Path,
    arguments: I,
    timeout: Duration,
    operation: &'static str,
) -> Result<CommandOutput, DockerRuntimeTargetError<E>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut child = Command::new(executable)
        .args(arguments)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(DockerRuntimeTargetError::Spawn)?;
    let mut stdout = child.stdout.take().expect("stdout is configured as piped");
    let reader = thread::spawn(move || {
        let mut captured = Vec::new();
        let mut overflowed = false;
        let mut buffer = [0_u8; 4096];
        loop {
            let read = stdout.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            let remaining = MAX_COMMAND_OUTPUT.saturating_sub(captured.len());
            let retained = remaining.min(read);
            captured.extend_from_slice(&buffer[..retained]);
            overflowed |= retained != read;
        }
        Ok::<_, io::Error>((captured, overflowed))
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(WAIT_INTERVAL),
            Ok(None) => {
                let terminate_result = child.kill();
                let wait_result = child.wait();
                let reader_result = join_reader(reader);
                terminate_result.map_err(DockerRuntimeTargetError::Terminate)?;
                wait_result.map_err(DockerRuntimeTargetError::Wait)?;
                drop(reader_result?);
                return Err(DockerRuntimeTargetError::TimedOut(operation));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                drop(join_reader(reader)?);
                return Err(DockerRuntimeTargetError::Wait(error));
            }
        }
    };
    let (stdout, overflowed) = join_reader(reader)?;
    Ok(CommandOutput {
        status,
        stdout,
        overflowed,
    })
}

fn join_reader<E>(
    reader: thread::JoinHandle<io::Result<(Vec<u8>, bool)>>,
) -> Result<(Vec<u8>, bool), DockerRuntimeTargetError<E>> {
    reader
        .join()
        .map_err(|_| DockerRuntimeTargetError::ReaderPanicked)?
        .map_err(DockerRuntimeTargetError::Read)
}

fn valid_name(value: &str, maximum_length: usize) -> bool {
    !value.is_empty()
        && value.len() <= maximum_length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn current_uid() -> u32 {
    // SAFETY: `geteuid` has no preconditions.
    unsafe { libc::geteuid() }
}

fn container_name(installation_id: &InstallationId) -> String {
    format!("{CONTAINER_NAME_PREFIX}{installation_id}")
}

fn spec_fingerprint_and_sources<'a, E>(
    spec: &'a RuntimeInstallationSpec,
) -> Result<(String, Vec<ContainerImageSource<'a>>), DockerRuntimeTargetError<E>> {
    if spec.runtime().kind() != RuntimeKind::Container {
        return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
    }
    let mut hasher = Sha256::new();
    hash_field(&mut hasher, spec.identity().installation_id().to_string());
    hash_field(&mut hasher, spec.identity().app_id().as_str());
    hash_field(&mut hasher, spec.identity().publisher_id().as_str());
    hash_field(&mut hasher, spec.version().to_string());
    hash_field(&mut hasher, "container");
    hash_field(&mut hasher, "network-egress");
    hash_field(&mut hasher, spec.network().as_str());
    hash_field(&mut hasher, "always-on");
    hash_field(&mut hasher, if spec.always_on() { "1" } else { "0" });
    hash_field(&mut hasher, "share-services");
    hash_field(&mut hasher, if spec.share_services() { "1" } else { "0" });
    if let Some(provider) = spec.service_provider() {
        hash_field(&mut hasher, "service-provider");
        hash_field(&mut hasher, provider.kind().as_str());
        hash_field(&mut hasher, provider.isolation().as_str());
    }

    let mut sources = Vec::new();
    if spec.runtime().has_services() {
        hash_field(&mut hasher, "services");
        for service in spec.runtime().services() {
            hash_service(&mut hasher, service);
            sources.push(ContainerImageSource::Service(service));
        }
    } else {
        let mut artifact = None;
        for entrypoint in spec.runtime().entrypoints() {
            hash_field(&mut hasher, entrypoint.id().as_str());
            match entrypoint.target() {
                RuntimeEntrypointTarget::ContainerArtifact(path) => {
                    if artifact.replace(path).is_some() {
                        return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
                    }
                    hash_field(&mut hasher, "container-artifact");
                    hash_field(&mut hasher, path.as_str());
                }
                RuntimeEntrypointTarget::Endpoint(endpoint) => {
                    hash_endpoint(&mut hasher, endpoint);
                }
                RuntimeEntrypointTarget::WebAsset(_)
                | RuntimeEntrypointTarget::NativeArtifact(_) => {
                    return Err(DockerRuntimeTargetError::InvalidRuntimeSpec);
                }
            }
        }
        let artifact = artifact.ok_or(DockerRuntimeTargetError::InvalidRuntimeSpec)?;
        sources.push(ContainerImageSource::Artifact(artifact));
    }

    if spec.runtime().has_services() {
        for entrypoint in spec.runtime().entrypoints() {
            hash_field(&mut hasher, entrypoint.id().as_str());
            match entrypoint.target() {
                RuntimeEntrypointTarget::Endpoint(endpoint) => {
                    hash_endpoint(&mut hasher, endpoint);
                }
                _ => return Err(DockerRuntimeTargetError::InvalidRuntimeSpec),
            }
        }
    }

    Ok((hex(&hasher.finalize()), sources))
}

fn hash_endpoint(hasher: &mut Sha256, endpoint: &rumahl_core::ContainerEndpoint) {
    hash_field(hasher, "endpoint");
    hash_field(hasher, endpoint.id().as_str());
    if let Some(service) = endpoint.service() {
        hash_field(hasher, "service");
        hash_field(hasher, service.as_str());
    }
    if let Some(http) = endpoint.http() {
        hash_field(hasher, "http");
        hash_field(hasher, http.protocol().as_str());
        hash_field(hasher, http.port().to_string());
        hash_field(hasher, http.path());
        hash_field(hasher, http.health_path().unwrap_or_default());
    }
}

fn hash_service(hasher: &mut Sha256, service: &rumahl_core::ContainerService) {
    hash_field(hasher, service.id().as_str());
    hash_field(hasher, service.image().as_str());
    if let Some(kind) = service.service_kind() {
        hash_field(hasher, "service-kind");
        hash_field(hasher, kind.as_str());
    }
    hash_field(hasher, "sharing");
    hash_field(hasher, service.sharing().as_str());
    if let Some(environment) = service.sharing_env() {
        hash_field(hasher, "sharing-env");
        for name in [
            environment.host(),
            environment.port(),
            environment.database(),
            environment.user(),
            environment.password(),
        ]
        .into_iter()
        .flatten()
        {
            hash_field(hasher, name.as_str());
        }
    }
    if let Some(version) = service.min_version() {
        hash_field(hasher, "min-version");
        hash_field(hasher, &version.to_string());
    }
    if let Some(version) = service.fixed_version() {
        hash_field(hasher, "fixed-version");
        hash_field(hasher, &version.to_string());
    }
    hash_field(hasher, service.network().as_str());
    hash_field(hasher, service.user().as_str());
    hash_field(
        hasher,
        if service.read_only_rootfs() {
            "read-only"
        } else {
            "writable"
        },
    );
    for dependency in service.depends_on() {
        hash_field(hasher, "depends-on");
        hash_field(hasher, dependency.as_str());
    }
    for entry in service.environment() {
        hash_field(hasher, "environment");
        hash_field(hasher, entry.name().as_str());
        match entry.value() {
            rumahl_core::ContainerEnvironmentValue::Plain(value) => {
                hash_field(hasher, "value");
                hash_field(hasher, value);
            }
            rumahl_core::ContainerEnvironmentValue::Secret(name) => {
                hash_field(hasher, "secret");
                hash_field(hasher, name.as_str());
            }
        }
    }
    for volume in service.volumes() {
        hash_field(hasher, "volume");
        hash_field(hasher, volume.name().as_str());
        hash_field(hasher, volume.path().as_str());
        hash_field(hasher, if volume.read_only() { "1" } else { "0" });
    }
    for port in service.ports() {
        hash_field(hasher, "port");
        hash_field(hasher, port.container().to_string());
        hash_field(hasher, port.host().to_string());
        hash_field(hasher, port.protocol().as_str());
    }
    for capability in service.capabilities() {
        hash_field(hasher, "capability");
        hash_field(hasher, capability.as_str());
    }
    for device in service.devices() {
        hash_field(hasher, "device");
        hash_field(hasher, device.as_path());
    }
    for sysctl in service.sysctls() {
        hash_field(hasher, "sysctl");
        hash_field(hasher, sysctl.name());
        hash_field(hasher, sysctl.value());
    }
    for argument in service.command() {
        hash_field(hasher, "command");
        hash_field(hasher, argument);
    }
}

fn hash_field(hasher: &mut Sha256, value: impl AsRef<[u8]>) {
    let value = value.as_ref();
    hasher.update((value.len() as u64).to_be_bytes());
    hasher.update(value);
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

fn validate_image_id<E>(value: &str) -> Result<(), DockerRuntimeTargetError<E>> {
    DockerImageReference::parse(value.to_owned())
        .map(|_| ())
        .map_err(|_| DockerRuntimeTargetError::InvalidOutput("image inspection"))
}

fn remove_namespace_if_empty<E>(path: &Path) -> Result<(), DockerRuntimeTargetError<E>> {
    match fs::remove_dir(path.join(SECRET_DIRECTORY)) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(DockerRuntimeTargetError::Namespace(error)),
    }
    match fs::remove_dir(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(DockerRuntimeTargetError::Namespace(error)),
    }
}

impl fmt::Display for DockerImageReferenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Docker image reference must use an immutable SHA-256 digest"
        )
    }
}

impl Error for DockerImageReferenceError {}

impl fmt::Display for DockerRuntimeTargetConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ExecutableMustBeAbsolute => write!(f, "Docker executable path must be absolute"),
            Self::RuntimeRootMustBeAbsolute => write!(f, "runtime root path must be absolute"),
            Self::RuntimeRootCannotContainComma => {
                write!(
                    f,
                    "runtime root path must be UTF-8 and cannot contain a comma"
                )
            }
            Self::InvalidNetwork => write!(f, "Docker network name is invalid"),
            Self::InvalidSupervisorInstance => write!(f, "supervisor instance name is invalid"),
            Self::ZeroCommandTimeout => write!(f, "Docker command timeout must be non-zero"),
            Self::InvalidStopTimeout => write!(f, "Docker stop timeout must be 1 to 60 seconds"),
            Self::AppsRootMustBeAbsolute => {
                write!(f, "app data root must be an absolute path")
            }
            Self::InvalidAppUser => write!(f, "app containers may not run as root"),
            Self::ChannelDirMustBeAbsolute => {
                write!(f, "app channel directory must be an absolute path")
            }
            Self::ZeroEndpointReadinessTimeout => {
                write!(f, "endpoint readiness timeout must be non-zero")
            }
        }
    }
}

impl Error for DockerRuntimeTargetConfigError {}

impl<E> fmt::Display for DockerRuntimeTargetError<E>
where
    E: Error,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRuntimeSpec => write!(f, "runtime specification is not a container app"),
            Self::ImageResolution(_) => write!(f, "container image resolution failed"),
            Self::RuntimeRoot(_) => write!(f, "runtime root inspection failed"),
            Self::RuntimeRootIsNotDirectory => {
                write!(f, "runtime root is not a non-symlink directory")
            }
            Self::RuntimeRootOwnerMismatch { expected, actual } => write!(
                f,
                "runtime root owner UID {actual} does not match supervisor UID {expected}"
            ),
            Self::RuntimeRootPermissions(mode) => {
                write!(
                    f,
                    "runtime root permissions {mode:o} allow non-owner writes"
                )
            }
            Self::Namespace(_) => write!(f, "runtime namespace operation failed"),
            Self::NamespaceIsNotDirectory => {
                write!(f, "runtime namespace is not a non-symlink directory")
            }
            Self::NamespaceOwnerMismatch { expected, actual } => write!(
                f,
                "runtime namespace owner UID {actual} does not match supervisor UID {expected}"
            ),
            Self::NamespacePermissions(mode) => write!(
                f,
                "runtime namespace permissions {mode:o} allow non-owner writes"
            ),
            Self::Spawn(_) => write!(f, "failed to execute Docker CLI"),
            Self::Read(_) => write!(f, "failed to read Docker CLI output"),
            Self::Wait(_) => write!(f, "failed while waiting for Docker CLI"),
            Self::Terminate(_) => write!(f, "failed to terminate Docker CLI"),
            Self::ReaderPanicked => write!(f, "Docker CLI output reader failed"),
            Self::TimedOut(operation) => write!(f, "Docker operation '{operation}' timed out"),
            Self::CommandFailed { operation, status } => {
                write!(
                    f,
                    "Docker operation '{operation}' failed with status {status:?}"
                )
            }
            Self::OutputTooLarge(operation) => {
                write!(f, "Docker operation '{operation}' returned too much output")
            }
            Self::InvalidOutput(operation) => {
                write!(f, "Docker operation '{operation}' returned invalid output")
            }
            Self::EndpointNotReady => write!(
                f,
                "the container started but its declared HTTP endpoint did not become ready"
            ),
            Self::ServiceStorage(_) => write!(f, "container service storage preparation failed"),
            Self::ServiceSecretInvalid => write!(f, "container service secret is malformed"),
            Self::ServiceEndpointAmbiguous => {
                write!(f, "more than one service container claims the app endpoint")
            }
            Self::SharedServiceInUse => {
                write!(f, "the shared service is still used by another app")
            }
            Self::SharedServiceProvisioning => {
                write!(f, "shared service data isolation could not be provisioned")
            }
        }
    }
}

impl<E> Error for DockerRuntimeTargetError<E>
where
    E: Error + 'static,
{
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::ImageResolution(error) => Some(error),
            Self::RuntimeRoot(error)
            | Self::Namespace(error)
            | Self::Spawn(error)
            | Self::Read(error)
            | Self::Wait(error)
            | Self::Terminate(error)
            | Self::ServiceStorage(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::test_support::unique_test_root;
    use rumahl_core::{
        AppId, AppIdentity, AppVersion, ContainerHttpEndpoint, InstallationId, PublisherId,
        RuntimeDescriptor, RuntimeEndpointId, RuntimeEntrypoint, RuntimeEntrypointId,
    };

    struct UnusedImageResolver;

    impl DockerImageResolver for UnusedImageResolver {
        type Error = Infallible;

        fn resolve_image(
            &self,
            _spec: &RuntimeInstallationSpec,
            _source: ContainerImageSource<'_>,
        ) -> Result<DockerImageReference, Self::Error> {
            unreachable!("namespace tests do not resolve images")
        }
    }

    fn container_spec(version: AppVersion, artifact: &str) -> RuntimeInstallationSpec {
        let mut runtime = RuntimeDescriptor::container();
        runtime
            .add_entrypoint(RuntimeEntrypoint::container_artifact(
                RuntimeEntrypointId::parse("service").unwrap(),
                PackagePath::parse(artifact).unwrap(),
            ))
            .unwrap();
        RuntimeInstallationSpec::new(
            AppIdentity::new(
                AppId::parse("com.rumahl.test").unwrap(),
                InstallationId::new(),
                PublisherId::parse("com.rumahl").unwrap(),
            ),
            version,
            runtime,
        )
    }

    #[test]
    fn accepts_only_immutable_sha256_image_references() {
        let digest = "a".repeat(64);
        assert!(DockerImageReference::parse(format!("registry.local/app@sha256:{digest}")).is_ok());
        assert!(DockerImageReference::parse(format!("sha256:{digest}")).is_ok());
        assert_eq!(
            DockerImageReference::parse("registry.local/app:latest").unwrap_err(),
            DockerImageReferenceError::Mutable
        );
        assert_eq!(
            DockerImageReference::parse(format!("registry.local/app@sha256:{}", "A".repeat(64)))
                .unwrap_err(),
            DockerImageReferenceError::InvalidDigest
        );
    }

    #[test]
    fn validates_app_storage_configuration() {
        let root = unique_test_root('s');
        let config =
            DockerRuntimeTargetConfig::new("/usr/bin/docker", &root, "rumahl-apps", "system")
                .unwrap();
        assert_eq!(
            config
                .clone()
                .with_app_storage("relative", 1000)
                .unwrap_err(),
            DockerRuntimeTargetConfigError::AppsRootMustBeAbsolute
        );
        assert_eq!(
            config.clone().with_app_storage(&root, 0).unwrap_err(),
            DockerRuntimeTargetConfigError::InvalidAppUser
        );
        let configured = config.with_app_storage(&root, 1000).unwrap();
        assert_eq!(configured.app_user(), Some(1000));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_channel_mount_is_optional_but_never_followed_through_a_symlink() {
        let root = unique_test_root('c');
        let channel = root.join("channel");
        fs::create_dir_all(&channel).unwrap();
        let target = DockerRuntimeTarget::new(
            DockerRuntimeTargetConfig::new("/usr/bin/docker", &root, "rumahl-apps", "system")
                .unwrap()
                .with_channel_dir(&channel)
                .unwrap(),
            UnusedImageResolver,
        );
        let mount = target.channel_mount().unwrap().unwrap();
        assert!(mount.contains(&format!(
            "src={}",
            channel.canonicalize().unwrap().display()
        )));
        assert!(mount.ends_with("dst=/run/rumahl/channel,readonly,bind-propagation=rprivate"));

        // Missing until the platform listener starts: no mount, no failure.
        let later = root.join("later");
        let target = DockerRuntimeTarget::new(
            DockerRuntimeTargetConfig::new("/usr/bin/docker", &root, "rumahl-apps", "system")
                .unwrap()
                .with_channel_dir(&later)
                .unwrap(),
            UnusedImageResolver,
        );
        assert_eq!(target.channel_mount().unwrap(), None);

        // A symlinked channel directory never decides where a container mounts.
        let link = root.join("linked");
        std::os::unix::fs::symlink(&channel, &link).unwrap();
        let target = DockerRuntimeTarget::new(
            DockerRuntimeTargetConfig::new("/usr/bin/docker", &root, "rumahl-apps", "system")
                .unwrap()
                .with_channel_dir(&link)
                .unwrap(),
            UnusedImageResolver,
        );
        assert!(target.channel_mount().is_err());

        assert_eq!(
            DockerRuntimeTargetConfig::new("/usr/bin/docker", &root, "rumahl-apps", "system")
                .unwrap()
                .with_channel_dir("relative")
                .unwrap_err(),
            DockerRuntimeTargetConfigError::ChannelDirMustBeAbsolute
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_data_mount_is_contained_and_the_container_user_follows_it() {
        let root = unique_test_root('s');
        let apps = root.join("apps");
        let data = apps.join("com.rumahl.test");
        fs::create_dir_all(&data).unwrap();
        let target = DockerRuntimeTarget::new(
            DockerRuntimeTargetConfig::new("/usr/bin/docker", &root, "rumahl-apps", "system")
                .unwrap()
                .with_app_storage(&apps, 1000)
                .unwrap(),
            UnusedImageResolver,
        );
        let spec = container_spec(AppVersion::new(1, 0, 0), "runtime/server.oci");
        let with_data = spec.clone().with_data_dir(&data);

        let mount = target.data_mount(&with_data).unwrap().unwrap();
        assert!(mount.starts_with("type=bind,src="));
        assert!(mount.ends_with("dst=/data,bind-propagation=rprivate"));
        assert!(mount.contains(&format!("src={}", data.canonicalize().unwrap().display())));
        assert_eq!(target.container_user(), "1000");
        // Without storage configured the mount is refused, never guessed.
        assert_eq!(target.data_mount(&spec).unwrap(), None);
        let outside = root.join("outside");
        fs::create_dir_all(&outside).unwrap();
        assert!(
            target
                .data_mount(&with_data.with_data_dir(&outside))
                .is_err()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn validates_trusted_docker_configuration() {
        assert_eq!(
            DockerRuntimeTargetConfig::new("docker", "/run/rumahl/apps", "rumahl-apps", "system")
                .unwrap_err(),
            DockerRuntimeTargetConfigError::ExecutableMustBeAbsolute
        );
        assert_eq!(
            DockerRuntimeTargetConfig::new("/usr/bin/docker", "relative", "rumahl-apps", "system")
                .unwrap_err(),
            DockerRuntimeTargetConfigError::RuntimeRootMustBeAbsolute
        );
        assert_eq!(
            DockerRuntimeTargetConfig::new(
                "/usr/bin/docker",
                "/run/rumahl/apps",
                "host,other",
                "system"
            )
            .unwrap_err(),
            DockerRuntimeTargetConfigError::InvalidNetwork
        );
    }

    #[test]
    fn fingerprints_complete_runtime_specification() {
        let original = container_spec(AppVersion::new(1, 0, 0), "runtime/server.oci");
        let changed_version = RuntimeInstallationSpec::new(
            original.identity().clone(),
            AppVersion::new(1, 0, 1),
            original.runtime().clone(),
        );
        let changed_artifact = RuntimeInstallationSpec::new(
            original.identity().clone(),
            original.version(),
            container_spec(AppVersion::new(1, 0, 0), "runtime/other.oci")
                .runtime()
                .clone(),
        );

        let original_fingerprint = spec_fingerprint_and_sources::<Infallible>(&original)
            .unwrap()
            .0;
        assert_eq!(
            original_fingerprint,
            spec_fingerprint_and_sources::<Infallible>(&original)
                .unwrap()
                .0
        );
        assert_ne!(
            original_fingerprint,
            spec_fingerprint_and_sources::<Infallible>(&changed_version)
                .unwrap()
                .0
        );
        assert_ne!(
            original_fingerprint,
            spec_fingerprint_and_sources::<Infallible>(&changed_artifact)
                .unwrap()
                .0
        );

        let with_endpoint = |port| {
            let mut runtime = original.runtime().clone();
            runtime
                .add_entrypoint(RuntimeEntrypoint::container_endpoint(
                    RuntimeEntrypointId::parse("main").unwrap(),
                    RuntimeEndpointId::parse("web").unwrap(),
                    ContainerHttpEndpoint::http(port, "/", None).unwrap(),
                ))
                .unwrap();
            RuntimeInstallationSpec::new(original.identity().clone(), original.version(), runtime)
        };
        let first = spec_fingerprint_and_sources::<Infallible>(&with_endpoint(8080))
            .unwrap()
            .0;
        let second = spec_fingerprint_and_sources::<Infallible>(&with_endpoint(9090))
            .unwrap()
            .0;
        assert_ne!(first, second);

        let egress = RuntimeInstallationSpec::new(
            original.identity().clone(),
            original.version(),
            original.runtime().clone(),
        )
        .with_network_egress(true);
        let always_on = RuntimeInstallationSpec::new(
            original.identity().clone(),
            original.version(),
            original.runtime().clone(),
        )
        .with_always_on(true);
        assert_ne!(
            original_fingerprint,
            spec_fingerprint_and_sources::<Infallible>(&egress)
                .unwrap()
                .0
        );
        assert_ne!(
            original_fingerprint,
            spec_fingerprint_and_sources::<Infallible>(&always_on)
                .unwrap()
                .0
        );
    }

    #[test]
    fn creates_private_secret_namespace_and_rejects_insecure_replay() {
        let root = unique_test_root('m');
        let target = DockerRuntimeTarget::new(
            DockerRuntimeTargetConfig::new("/usr/bin/docker", &root, "rumahl-apps", "system")
                .unwrap(),
            UnusedImageResolver,
        );
        let installation_id = InstallationId::new();
        let (namespace, created) = target.ensure_namespace(&installation_id).unwrap();
        assert!(created);
        assert_eq!(
            fs::metadata(&namespace).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(namespace.join(SECRET_DIRECTORY))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );

        fs::set_permissions(&namespace, fs::Permissions::from_mode(0o770)).unwrap();
        assert!(matches!(
            target.ensure_namespace(&installation_id),
            Err(DockerRuntimeTargetError::NamespacePermissions(0o770))
        ));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn derives_a_per_installation_network_name() {
        let root = unique_test_root('n');
        let config =
            DockerRuntimeTargetConfig::new("/usr/bin/docker", &root, "rumahl-apps", "system")
                .unwrap();
        let installation = InstallationId::new();
        let name = config.network_name(&installation);
        assert_eq!(name, format!("rumahl-apps-{installation}"));
        assert!(valid_name(&name, 63));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn endpoint_addresses_must_be_private_container_addresses() {
        assert!(RuntimeEndpointAddress::new(Ipv4Addr::new(172, 30, 0, 2), 8080).is_ok());
        for host in [
            Ipv4Addr::LOCALHOST,
            Ipv4Addr::new(169, 254, 1, 1),
            Ipv4Addr::new(8, 8, 8, 8),
        ] {
            assert!(RuntimeEndpointAddress::new(host, 8080).is_err());
        }
        assert!(RuntimeEndpointAddress::new(Ipv4Addr::new(172, 30, 0, 2), 0).is_err());
    }

    #[test]
    fn per_app_network_is_created_internal_or_with_egress_and_verified() {
        let root = unique_test_root('n');
        let executable = root.join("docker");
        let installation = InstallationId::new();
        let name = format!("rumahl-apps-{installation}");
        let log = root.join("args.log");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\ncase \"$1 $2\" in\n  'network ls') echo '{}' ;;\n  'network inspect') echo 'false|true|{}' ;;\n  'network create') exit 0 ;;\n  *) exit 1 ;;\nesac\n",
            log.display(),
            name,
            installation
        );
        fs::write(&executable, script).unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let config =
            DockerRuntimeTargetConfig::new(&executable, &root, "rumahl-apps", "system").unwrap();
        let target = DockerRuntimeTarget::new(config, UnusedImageResolver);
        assert_eq!(
            target
                .ensure_network(&installation, NetworkEgress::Full)
                .unwrap(),
            (name.clone(), false)
        );

        // A lookalike network with the wrong egress mode is never attached.
        let script = format!(
            "#!/bin/sh\ncase \"$1 $2\" in\n  'network ls') echo '{}' ;;\n  'network inspect') echo 'true|true|{}' ;;\n  *) exit 1 ;;\nesac\n",
            name, installation
        );
        fs::write(&executable, script).unwrap();
        assert!(matches!(
            target.ensure_network(&installation, NetworkEgress::Full),
            Err(DockerRuntimeTargetError::InvalidOutput(
                "network inspection"
            ))
        ));

        // A missing network is created with --internal when egress is denied.
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\ncase \"$1 $2\" in\n  'network ls') exit 0 ;;\n  'network create') exit 0 ;;\n  *) exit 1 ;;\nesac\n",
            log.display()
        );
        fs::write(&executable, script).unwrap();
        assert_eq!(
            target
                .ensure_network(&installation, NetworkEgress::None)
                .unwrap(),
            (name.clone(), true)
        );
        let arguments = fs::read_to_string(&log).unwrap();
        assert!(arguments.contains("network create"));
        assert!(arguments.contains("--internal"));
        assert!(arguments.contains("--opt com.docker.network.bridge.enable_icc=false"));
        assert!(arguments.contains("--label com.rumahl.network.mode=none"));

        // A scoped reach gets a normal bridge with the mode label; the host
        // firewall, not the bridge flag, bounds the destinations.
        fs::write(&log, "").unwrap();
        assert_eq!(
            target
                .ensure_network(&installation, NetworkEgress::Internet)
                .unwrap(),
            (name.clone(), true)
        );
        let arguments = fs::read_to_string(&log).unwrap();
        assert!(arguments.contains("--label com.rumahl.network.mode=internet"));
        assert!(!arguments.contains("--internal"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn readiness_probe_requires_a_live_endpoint_and_a_successful_health_status() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0_u8; 512];
                let _ = stream.read(&mut request);
                let body = b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n";
                stream.write_all(body).unwrap();
            }
        });

        assert!(endpoint_answers(Ipv4Addr::LOCALHOST, port, None));
        assert!(endpoint_answers(Ipv4Addr::LOCALHOST, port, Some("/health")));
        server.join().unwrap();

        // The listener is gone: the port no longer answers.
        assert!(!endpoint_answers(Ipv4Addr::LOCALHOST, port, None));
    }

    #[test]
    fn readiness_probe_rejects_an_error_status() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 512];
            let _ = stream.read(&mut request);
            stream
                .write_all(b"HTTP/1.1 503 Service Unavailable\r\nConnection: close\r\n\r\n")
                .unwrap();
        });

        assert!(!endpoint_answers(
            Ipv4Addr::LOCALHOST,
            port,
            Some("/health")
        ));
        server.join().unwrap();
    }

    #[test]
    fn rejects_a_zero_endpoint_readiness_timeout() {
        let root = unique_test_root('r');
        assert_eq!(
            DockerRuntimeTargetConfig::new("/usr/bin/docker", &root, "rumahl-apps", "system")
                .unwrap()
                .with_endpoint_readiness_timeout(Duration::ZERO)
                .unwrap_err(),
            DockerRuntimeTargetConfigError::ZeroEndpointReadinessTimeout
        );
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn terminates_a_hung_docker_command() {
        let _spawn_guard = crate::test_support::process_spawn_guard();
        let root = unique_test_root('d');
        let executable = root.join("docker");
        fs::write(&executable, "#!/bin/sh\nexec /bin/sleep 5\n").unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();

        let started = Instant::now();
        let error = run_command::<_, _, Infallible>(
            &executable,
            std::iter::empty::<&str>(),
            Duration::from_millis(30),
            "test probe",
        )
        .unwrap_err();

        assert!(matches!(
            error,
            DockerRuntimeTargetError::TimedOut("test probe")
        ));
        assert!(started.elapsed() < Duration::from_secs(2));
        fs::remove_dir_all(root).unwrap();
    }
}
