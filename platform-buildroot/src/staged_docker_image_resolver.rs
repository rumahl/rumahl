use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use rumahl_core::ContainerService;

use crate::runtime_provider::RuntimeControlErrorDetails;
use crate::{
    ContainerImageSource, DockerImageReference, DockerImageResolver, RuntimeInstallationSpec,
};
use rumahl_core::RuntimeProgressReporter;

pub(crate) const METADATA_FILE: &str = "image-reference";
pub(crate) const FORMAT_VERSION: &str = "RDI1";
const MAX_METADATA_LENGTH: u64 = 2048;
const DEFAULT_PULL_TIMEOUT: Duration = Duration::from_secs(900);
const MAX_COMMAND_OUTPUT: usize = 256 * 1024;

#[derive(Debug, Clone)]
pub struct StagedDockerImageResolverConfig {
    root: PathBuf,
    docker: Option<PathBuf>,
    pull_timeout: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StagedDockerImageResolverConfigError {
    RootMustBeAbsolute,
    DockerMustBeAbsolute,
    ZeroPullTimeout,
}

#[derive(Debug, Clone)]
pub struct StagedDockerImageResolver {
    config: StagedDockerImageResolverConfig,
}

#[derive(Debug)]
pub enum StagedDockerImageResolverError {
    Root(io::Error),
    RootIsNotDirectory,
    RootOwnerMismatch { expected: u32, actual: u32 },
    RootPermissions(u32),
    InstallationDirectory(io::Error),
    InstallationPathIsNotDirectory,
    InstallationOwnerMismatch { expected: u32, actual: u32 },
    InstallationPermissions(u32),
    Open(io::Error),
    Metadata(io::Error),
    MetadataIsNotRegularFile,
    MetadataOwnerMismatch { expected: u32, actual: u32 },
    MetadataPermissions(u32),
    Read(io::Error),
    MetadataTooLarge,
    InvalidMetadata,
    ArtifactMismatch,
    InvalidImageReference,
    DockerNotConfigured,
    PullSpawn(io::Error),
    PullRead(io::Error),
    PullWait(io::Error),
    PullTerminate(io::Error),
    PullTimedOut,
    PullFailed { status: Option<i32>, detail: String },
    PullOutputTooLarge,
    InspectFailed(Option<i32>),
}

impl StagedDockerImageResolverConfig {
    pub fn new(root: impl Into<PathBuf>) -> Result<Self, StagedDockerImageResolverConfigError> {
        let root = root.into();
        if !root.is_absolute() {
            return Err(StagedDockerImageResolverConfigError::RootMustBeAbsolute);
        }
        Ok(Self {
            root,
            docker: None,
            pull_timeout: DEFAULT_PULL_TIMEOUT,
        })
    }

    pub fn with_docker(
        mut self,
        executable: impl Into<PathBuf>,
        timeout: Duration,
    ) -> Result<Self, StagedDockerImageResolverConfigError> {
        let executable = executable.into();
        if !executable.is_absolute() {
            return Err(StagedDockerImageResolverConfigError::DockerMustBeAbsolute);
        }
        if timeout.is_zero() {
            return Err(StagedDockerImageResolverConfigError::ZeroPullTimeout);
        }
        self.docker = Some(executable);
        self.pull_timeout = timeout;
        Ok(self)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn docker(&self) -> Option<&Path> {
        self.docker.as_deref()
    }
}

impl StagedDockerImageResolver {
    pub fn new(config: StagedDockerImageResolverConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &StagedDockerImageResolverConfig {
        &self.config
    }

    fn validate_directory(
        &self,
        path: &Path,
        root: bool,
    ) -> Result<(), StagedDockerImageResolverError> {
        let metadata = fs::symlink_metadata(path).map_err(|error| {
            if root {
                StagedDockerImageResolverError::Root(error)
            } else {
                StagedDockerImageResolverError::InstallationDirectory(error)
            }
        })?;
        if !metadata.file_type().is_dir() || metadata.file_type().is_symlink() {
            return Err(if root {
                StagedDockerImageResolverError::RootIsNotDirectory
            } else {
                StagedDockerImageResolverError::InstallationPathIsNotDirectory
            });
        }
        let expected = current_uid();
        if metadata.uid() != expected {
            return Err(if root {
                StagedDockerImageResolverError::RootOwnerMismatch {
                    expected,
                    actual: metadata.uid(),
                }
            } else {
                StagedDockerImageResolverError::InstallationOwnerMismatch {
                    expected,
                    actual: metadata.uid(),
                }
            });
        }
        let mode = metadata.mode() & 0o777;
        if mode & 0o022 != 0 {
            return Err(if root {
                StagedDockerImageResolverError::RootPermissions(mode)
            } else {
                StagedDockerImageResolverError::InstallationPermissions(mode)
            });
        }
        Ok(())
    }

    fn pull_image(
        &self,
        service: &ContainerService,
        progress: &RuntimeProgressReporter,
    ) -> Result<DockerImageReference, StagedDockerImageResolverError> {
        let docker = self
            .config
            .docker
            .as_ref()
            .ok_or(StagedDockerImageResolverError::DockerNotConfigured)?;
        let reference = service.image().as_str().to_owned();
        if let Some(image) = self.local_image(docker, &reference)? {
            progress(100, "App image is already available");
            return Ok(image);
        }
        progress(1, "Loading the app image");
        let output = run_pull_command(
            docker,
            &["pull".to_owned(), reference.clone()],
            self.config.pull_timeout,
            progress,
        )?;
        if !output.status.success() {
            return Err(StagedDockerImageResolverError::PullFailed {
                status: output.status.code(),
                detail: output.stderr,
            });
        }
        if output.overflowed {
            return Err(StagedDockerImageResolverError::PullOutputTooLarge);
        }
        let image = self
            .local_image(docker, &reference)?
            .ok_or(StagedDockerImageResolverError::InspectFailed(None))?;
        progress(100, "App image is ready");
        Ok(image)
    }

    fn local_image(
        &self,
        docker: &Path,
        reference: &str,
    ) -> Result<Option<DockerImageReference>, StagedDockerImageResolverError> {
        let inspected = run_command(
            docker,
            &[
                "image".to_owned(),
                "inspect".to_owned(),
                "--format".to_owned(),
                "{{.Id}}".to_owned(),
                reference.to_owned(),
            ],
            self.config.pull_timeout,
        )?;
        if !inspected.status.success() {
            return Ok(None);
        }
        let id = String::from_utf8_lossy(&inspected.stdout).trim().to_owned();
        DockerImageReference::parse(id)
            .map(Some)
            .map_err(|_| StagedDockerImageResolverError::InvalidImageReference)
    }

    fn read_metadata(
        &self,
        spec: &RuntimeInstallationSpec,
    ) -> Result<String, StagedDockerImageResolverError> {
        self.validate_directory(&self.config.root, true)?;
        let installation_root = self
            .config
            .root
            .join(spec.identity().installation_id().to_string());
        self.validate_directory(&installation_root, false)?;
        let path = installation_root.join(METADATA_FILE);
        let file = open_regular_file(&path)?;
        let metadata = file
            .metadata()
            .map_err(StagedDockerImageResolverError::Metadata)?;
        let expected = current_uid();
        if metadata.uid() != expected {
            return Err(StagedDockerImageResolverError::MetadataOwnerMismatch {
                expected,
                actual: metadata.uid(),
            });
        }
        let mode = metadata.mode() & 0o777;
        if mode & 0o022 != 0 {
            return Err(StagedDockerImageResolverError::MetadataPermissions(mode));
        }
        let mut bytes = Vec::with_capacity(MAX_METADATA_LENGTH as usize);
        file.take(MAX_METADATA_LENGTH + 1)
            .read_to_end(&mut bytes)
            .map_err(StagedDockerImageResolverError::Read)?;
        if bytes.len() > MAX_METADATA_LENGTH as usize {
            return Err(StagedDockerImageResolverError::MetadataTooLarge);
        }
        String::from_utf8(bytes).map_err(|_| StagedDockerImageResolverError::InvalidMetadata)
    }
}

fn summarize_stderr(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let line = text
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| {
            !line.is_empty() && !line.starts_with("Digest:") && !line.starts_with("Status:")
        })
        .unwrap_or("");
    line.chars()
        .filter(|character| !character.is_control())
        .take(240)
        .collect::<String>()
}

impl DockerImageResolver for StagedDockerImageResolver {
    type Error = StagedDockerImageResolverError;

    fn error_details(&self, error: &Self::Error) -> RuntimeControlErrorDetails {
        match error {
            StagedDockerImageResolverError::PullTimedOut => RuntimeControlErrorDetails::new(
                "image-pull-timeout",
                "loading the app image timed out",
            ),
            StagedDockerImageResolverError::PullFailed { status, detail } if detail.is_empty() => {
                RuntimeControlErrorDetails::new(
                    "image-pull-failed",
                    format!("loading the app image failed with status {status:?}"),
                )
            }
            StagedDockerImageResolverError::PullFailed { status, detail }
                if detail
                    .to_ascii_lowercase()
                    .contains("no space left on device") =>
            {
                RuntimeControlErrorDetails::new(
                    "storage-full",
                    "not enough free storage to download the app image",
                )
            }
            StagedDockerImageResolverError::PullFailed { status, detail } => {
                RuntimeControlErrorDetails::new(
                    "image-pull-failed",
                    format!("loading the app image failed ({status:?}): {detail}"),
                )
            }
            StagedDockerImageResolverError::DockerNotConfigured => RuntimeControlErrorDetails::new(
                "docker-unavailable",
                "the container engine is not configured",
            ),
            StagedDockerImageResolverError::PullSpawn(_) => RuntimeControlErrorDetails::new(
                "docker-unavailable",
                "the Docker CLI could not be started",
            ),
            StagedDockerImageResolverError::InspectFailed(_) => RuntimeControlErrorDetails::new(
                "image-inspect-failed",
                "the downloaded app image could not be inspected",
            ),
            StagedDockerImageResolverError::PullOutputTooLarge => RuntimeControlErrorDetails::new(
                "image-pull-failed",
                "the container engine returned too much output while pulling the image",
            ),
            StagedDockerImageResolverError::ArtifactMismatch
            | StagedDockerImageResolverError::InvalidMetadata => RuntimeControlErrorDetails::new(
                "image-import-failed",
                "the staged image metadata is invalid",
            ),
            StagedDockerImageResolverError::InvalidImageReference => {
                RuntimeControlErrorDetails::new(
                    "image-import-failed",
                    "the staged image reference is invalid",
                )
            }
            _ => RuntimeControlErrorDetails::new("image-resolution-failed", error.to_string()),
        }
    }

    fn resolve_image(
        &self,
        spec: &RuntimeInstallationSpec,
        source: ContainerImageSource<'_>,
    ) -> Result<DockerImageReference, Self::Error> {
        match source {
            ContainerImageSource::Artifact(artifact) => {
                let metadata = self.read_metadata(spec)?;
                let fields = metadata.split('\n').collect::<Vec<_>>();
                if fields.len() != 4 || fields[0] != FORMAT_VERSION || !fields[3].is_empty() {
                    return Err(StagedDockerImageResolverError::InvalidMetadata);
                }
                if fields[1] != artifact.as_str() {
                    return Err(StagedDockerImageResolverError::ArtifactMismatch);
                }
                DockerImageReference::parse(fields[2].to_owned())
                    .map_err(|_| StagedDockerImageResolverError::InvalidImageReference)
            }
            ContainerImageSource::Service(service) => {
                let noop: RuntimeProgressReporter = std::sync::Arc::new(|_, _| {});
                self.pull_image(service, &noop)
            }
        }
    }

    fn resolve_image_with_progress(
        &self,
        spec: &RuntimeInstallationSpec,
        source: ContainerImageSource<'_>,
        progress: &RuntimeProgressReporter,
    ) -> Result<DockerImageReference, Self::Error> {
        match source {
            ContainerImageSource::Artifact(_) => {
                let image = self.resolve_image(spec, source)?;
                progress(100, "Prepared app image");
                Ok(image)
            }
            ContainerImageSource::Service(service) => self.pull_image(service, progress),
        }
    }
}

fn open_regular_file(path: &Path) -> Result<File, StagedDockerImageResolverError> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .map_err(StagedDockerImageResolverError::Open)?;
    let metadata = file
        .metadata()
        .map_err(StagedDockerImageResolverError::Metadata)?;
    if !metadata.file_type().is_file() {
        return Err(StagedDockerImageResolverError::MetadataIsNotRegularFile);
    }
    Ok(file)
}

struct CommandOutput {
    status: std::process::ExitStatus,
    stdout: Vec<u8>,
    overflowed: bool,
    stderr: String,
}

fn run_command(
    executable: &Path,
    arguments: &[String],
    timeout: Duration,
) -> Result<CommandOutput, StagedDockerImageResolverError> {
    let mut child = Command::new(executable)
        .args(arguments)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(StagedDockerImageResolverError::PullSpawn)?;

    let mut stdout = child
        .stdout
        .take()
        .ok_or(StagedDockerImageResolverError::PullOutputTooLarge)?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or(StagedDockerImageResolverError::PullOutputTooLarge)?;
    let stdout_reader = thread::spawn(move || {
        let mut buffer = Vec::new();
        let mut overflowed = false;
        let mut chunk = [0_u8; 4096];
        loop {
            match stdout.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    if buffer.len() + read > MAX_COMMAND_OUTPUT {
                        overflowed = true;
                        break;
                    }
                    buffer.extend_from_slice(&chunk[..read]);
                }
                Err(_) => break,
            }
        }
        (buffer, overflowed)
    });
    let stderr_reader = thread::spawn(move || {
        let mut buffer = Vec::new();
        let mut chunk = [0_u8; 4096];
        loop {
            match stderr.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    if buffer.len() + read > MAX_COMMAND_OUTPUT {
                        break;
                    }
                    buffer.extend_from_slice(&chunk[..read]);
                }
                Err(_) => break,
            }
        }
        buffer
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(StagedDockerImageResolverError::PullTimedOut);
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(StagedDockerImageResolverError::PullWait(error));
            }
        }
    };
    let (stdout, overflowed) = stdout_reader
        .join()
        .map_err(|_| StagedDockerImageResolverError::PullOutputTooLarge)?;
    let stderr = stderr_reader.join().unwrap_or_default();
    let stderr = summarize_stderr(&stderr);
    Ok(CommandOutput {
        status,
        stdout,
        overflowed,
        stderr,
    })
}

#[derive(Default)]
struct PullLayer {
    fraction: f64,
    status: &'static str,
}

struct PullProgressState {
    layers: BTreeMap<String, PullLayer>,
    last_percent: u8,
    last_detail: String,
}

impl PullProgressState {
    fn new() -> Self {
        Self {
            layers: BTreeMap::new(),
            last_percent: 0,
            last_detail: String::new(),
        }
    }

    fn feed_line(&mut self, raw: &str, progress: &RuntimeProgressReporter) {
        let line = strip_ansi(raw);
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let whole_lower = line.to_ascii_lowercase();
        if whole_lower.contains("pulling from") {
            self.emit(1, "Loading the app image".to_owned(), progress);
            return;
        }
        if let Some((prefix, rest)) = line.split_once(": ") {
            let prefix = prefix.trim();
            if !prefix.is_empty()
                && prefix.len() <= 64
                && !prefix.contains(' ')
                && !prefix.starts_with("Digest")
                && !prefix.starts_with("Status")
            {
                let lower = rest.to_ascii_lowercase();
                let layer = self.layers.entry(prefix.to_owned()).or_default();
                if lower.contains("pull complete") || lower.contains("already exists") {
                    layer.fraction = 1.0;
                    layer.status = "done";
                } else if lower.contains("download complete") {
                    layer.fraction = layer.fraction.max(0.6);
                    layer.status = "download-complete";
                } else if lower.contains("verifying") {
                    layer.fraction = layer.fraction.max(0.55);
                    layer.status = "verifying";
                } else if lower.contains("extracting") {
                    let fraction = parse_size_fraction(rest).unwrap_or(0.2).clamp(0.0, 1.0);
                    layer.fraction = layer.fraction.max(0.6 + 0.35 * fraction);
                    layer.status = "extracting";
                } else if lower.contains("downloading") {
                    let fraction = parse_size_fraction(rest).unwrap_or(0.0).clamp(0.0, 1.0);
                    layer.fraction = layer.fraction.max(0.08 + 0.47 * fraction);
                    layer.status = "downloading";
                } else if lower.contains("waiting") {
                    layer.status = "waiting";
                } else if lower.contains("pulling fs layer") {
                    layer.status = "pulling";
                }
                let count = self.layers.len().max(1) as f64;
                let average: f64 = self
                    .layers
                    .values()
                    .map(|layer| layer.fraction)
                    .sum::<f64>()
                    / count;
                let percent = (average * 100.0).round().clamp(0.0, 99.0) as u8;
                let done = self
                    .layers
                    .values()
                    .filter(|layer| layer.status == "done")
                    .count();
                let extracting = self
                    .layers
                    .values()
                    .any(|layer| layer.status == "extracting");
                let phase =
                    if extracting {
                        "Extracting app image"
                    } else if self.layers.values().any(|layer| {
                        layer.status == "verifying" || layer.status == "download-complete"
                    }) {
                        "Verifying app image"
                    } else {
                        "Downloading app image"
                    };
                let detail = format!("{phase} ({done}/{} layers)", self.layers.len());
                self.emit(percent, detail, progress);
                return;
            }
        }
        if line.starts_with("Digest:") || line.starts_with("Status:") {
            self.emit(99, "Finalizing app image".to_owned(), progress);
        } else if self.last_detail.is_empty() {
            self.emit(1, "Loading the app image".to_owned(), progress);
        }
    }

    fn emit(&mut self, percent: u8, detail: String, progress: &RuntimeProgressReporter) {
        let percent = percent.max(self.last_percent).min(99);
        if percent == self.last_percent && detail == self.last_detail {
            return;
        }
        self.last_percent = percent;
        self.last_detail = detail;
        progress(percent, &self.last_detail);
    }
}

fn strip_ansi(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
            continue;
        }
        if character != '\u{1b}' {
            result.push(character);
        }
    }
    result
}

fn parse_size(value: &str) -> Option<f64> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let split = value
        .find(|character: char| !(character.is_ascii_digit() || character == '.'))
        .unwrap_or(value.len());
    let number = value[..split].parse::<f64>().ok()?;
    if !number.is_finite() || number < 0.0 {
        return None;
    }
    let unit = value[split..].trim().to_ascii_lowercase();
    let multiplier = match unit.as_str() {
        "b" | "" => 1.0,
        "k" | "kb" | "kib" => 1024.0,
        "m" | "mb" | "mib" => 1024.0 * 1024.0,
        "g" | "gb" | "gib" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some(number * multiplier)
}

fn parse_size_fraction(value: &str) -> Option<f64> {
    for token in value.split_whitespace() {
        let token = token.trim_matches(['[', ']', ',', ';']);
        if let Some((current, total)) = token.split_once('/') {
            let current = parse_size(current)?;
            let total = parse_size(total)?;
            if total > 0.0 {
                return Some(current / total);
            }
        }
    }
    None
}

fn run_pull_command(
    executable: &Path,
    arguments: &[String],
    timeout: Duration,
    progress: &RuntimeProgressReporter,
) -> Result<CommandOutput, StagedDockerImageResolverError> {
    let mut child = Command::new(executable)
        .args(arguments)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(StagedDockerImageResolverError::PullSpawn)?;
    let stdout = child
        .stdout
        .take()
        .ok_or(StagedDockerImageResolverError::PullOutputTooLarge)?;
    let stderr = child
        .stderr
        .take()
        .ok_or(StagedDockerImageResolverError::PullOutputTooLarge)?;
    let state = std::sync::Arc::new(std::sync::Mutex::new(PullProgressState::new()));
    let stdout_reader = spawn_pull_reader(stdout, state.clone(), progress.clone());
    let stderr_reader = spawn_pull_reader(stderr, state, progress.clone());
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(StagedDockerImageResolverError::PullTimedOut);
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(StagedDockerImageResolverError::PullWait(error));
            }
        }
    };
    let (stdout, stdout_overflow) = stdout_reader
        .join()
        .map_err(|_| StagedDockerImageResolverError::PullOutputTooLarge)?;
    let (stderr, stderr_overflow) = stderr_reader
        .join()
        .map_err(|_| StagedDockerImageResolverError::PullOutputTooLarge)?;
    Ok(CommandOutput {
        status,
        stdout,
        overflowed: stdout_overflow || stderr_overflow,
        stderr: summarize_stderr(&stderr),
    })
}

fn spawn_pull_reader<R: Read + Send + 'static>(
    mut stream: R,
    state: std::sync::Arc<std::sync::Mutex<PullProgressState>>,
    progress: RuntimeProgressReporter,
) -> thread::JoinHandle<(Vec<u8>, bool)> {
    thread::spawn(move || {
        let mut buffer = Vec::new();
        let mut overflowed = false;
        let mut pending = Vec::new();
        let mut chunk = [0_u8; 4096];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => {
                    let remaining = MAX_COMMAND_OUTPUT.saturating_sub(buffer.len());
                    let retained = remaining.min(read);
                    buffer.extend_from_slice(&chunk[..retained]);
                    overflowed |= retained != read;
                    pending.extend_from_slice(&chunk[..read]);
                    while let Some(position) = pending
                        .iter()
                        .position(|byte| *byte == b'\n' || *byte == b'\r')
                    {
                        let line: Vec<u8> = pending.drain(..=position).collect();
                        let text = String::from_utf8_lossy(&line);
                        if let Ok(mut state) = state.lock() {
                            state.feed_line(&text, &progress);
                        }
                    }
                }
                Err(_) => break,
            }
        }
        if !pending.is_empty() {
            let text = String::from_utf8_lossy(&pending);
            if let Ok(mut state) = state.lock() {
                state.feed_line(&text, &progress);
            }
        }
        (buffer, overflowed)
    })
}

fn current_uid() -> u32 {
    // SAFETY: `geteuid` has no preconditions.
    unsafe { libc::geteuid() }
}

impl fmt::Display for StagedDockerImageResolverConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RootMustBeAbsolute => write!(f, "staged image root path must be absolute"),
            Self::DockerMustBeAbsolute => write!(f, "Docker executable path must be absolute"),
            Self::ZeroPullTimeout => write!(f, "registry pull timeout must be non-zero"),
        }
    }
}

impl Error for StagedDockerImageResolverConfigError {}

impl fmt::Display for StagedDockerImageResolverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Root(_) => write!(f, "staged image root inspection failed"),
            Self::RootIsNotDirectory => {
                write!(f, "staged image root is not a non-symlink directory")
            }
            Self::RootOwnerMismatch { expected, actual } => write!(
                f,
                "staged image root owner UID {actual} does not match supervisor UID {expected}"
            ),
            Self::RootPermissions(mode) => write!(
                f,
                "staged image root permissions {mode:o} allow non-owner writes"
            ),
            Self::InstallationDirectory(_) => {
                write!(f, "staged installation directory inspection failed")
            }
            Self::InstallationPathIsNotDirectory => {
                write!(f, "staged installation path is not a non-symlink directory")
            }
            Self::InstallationOwnerMismatch { expected, actual } => write!(
                f,
                "staged installation owner UID {actual} does not match supervisor UID {expected}"
            ),
            Self::InstallationPermissions(mode) => write!(
                f,
                "staged installation permissions {mode:o} allow non-owner writes"
            ),
            Self::Open(_) => write!(f, "staged image metadata open failed"),
            Self::Metadata(_) => write!(f, "staged image metadata inspection failed"),
            Self::MetadataIsNotRegularFile => {
                write!(f, "staged image metadata is not a regular file")
            }
            Self::MetadataOwnerMismatch { expected, actual } => write!(
                f,
                "staged image metadata owner UID {actual} does not match supervisor UID {expected}"
            ),
            Self::MetadataPermissions(mode) => write!(
                f,
                "staged image metadata permissions {mode:o} allow non-owner writes"
            ),
            Self::Read(_) => write!(f, "staged image metadata read failed"),
            Self::MetadataTooLarge => write!(f, "staged image metadata is too large"),
            Self::InvalidMetadata => write!(f, "staged image metadata is invalid"),
            Self::ArtifactMismatch => {
                write!(
                    f,
                    "staged image does not match the declared package artifact"
                )
            }
            Self::InvalidImageReference => {
                write!(
                    f,
                    "staged image reference is not an immutable SHA-256 reference"
                )
            }
            Self::DockerNotConfigured => {
                write!(f, "registry pull is not configured for this supervisor")
            }
            Self::PullSpawn(_) => write!(f, "registry pull could not start Docker"),
            Self::PullRead(_) => write!(f, "registry pull could not read Docker output"),
            Self::PullWait(_) => write!(f, "registry pull could not wait for Docker"),
            Self::PullTerminate(_) => write!(f, "registry pull could not stop Docker"),
            Self::PullTimedOut => write!(f, "registry pull timed out"),
            Self::PullFailed { status, .. } => {
                write!(f, "registry pull failed with status {status:?}")
            }
            Self::PullOutputTooLarge => write!(f, "registry pull returned too much output"),
            Self::InspectFailed(status) => {
                write!(f, "pulled image inspection failed with status {status:?}")
            }
        }
    }
}

impl Error for StagedDockerImageResolverError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Root(error)
            | Self::InstallationDirectory(error)
            | Self::Open(error)
            | Self::Metadata(error)
            | Self::Read(error)
            | Self::PullSpawn(error)
            | Self::PullRead(error)
            | Self::PullWait(error)
            | Self::PullTerminate(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use rumahl_core::{
        AppId, AppIdentity, AppVersion, ContainerImageReference, InstallationId, PackagePath,
        PublisherId, RuntimeDescriptor, RuntimeEntrypointId,
    };

    use super::*;
    use crate::test_support::unique_test_root;

    fn spec() -> RuntimeInstallationSpec {
        RuntimeInstallationSpec::new(
            AppIdentity::new(
                AppId::parse("com.rumahl.test").unwrap(),
                InstallationId::new(),
                PublisherId::parse("com.rumahl").unwrap(),
            ),
            AppVersion::new(1, 0, 0),
            RuntimeDescriptor::container(),
        )
    }

    fn staged_resolver(
        metadata: &str,
    ) -> (PathBuf, StagedDockerImageResolver, RuntimeInstallationSpec) {
        let root = unique_test_root('i');
        let spec = spec();
        let installation_root = root.join(spec.identity().installation_id().to_string());
        fs::create_dir(&installation_root).unwrap();
        fs::write(installation_root.join(METADATA_FILE), metadata).unwrap();
        let resolver =
            StagedDockerImageResolver::new(StagedDockerImageResolverConfig::new(&root).unwrap());
        (root, resolver, spec)
    }

    #[test]
    fn resolves_matching_immutable_staged_image() {
        let digest = "a".repeat(64);
        let metadata = format!("RDI1\nruntime/server.oci\nsha256:{digest}\n");
        let (root, resolver, spec) = staged_resolver(&metadata);

        let image = resolver
            .resolve_image(
                &spec,
                ContainerImageSource::Artifact(&PackagePath::parse("runtime/server.oci").unwrap()),
            )
            .unwrap();

        assert_eq!(image.as_str(), format!("sha256:{digest}"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_artifact_mismatch_and_mutable_reference() {
        let digest = "b".repeat(64);
        let metadata = format!("RDI1\nruntime/other.oci\nsha256:{digest}\n");
        let (root, resolver, spec) = staged_resolver(&metadata);
        assert!(matches!(
            resolver.resolve_image(
                &spec,
                ContainerImageSource::Artifact(&PackagePath::parse("runtime/server.oci").unwrap())
            ),
            Err(StagedDockerImageResolverError::ArtifactMismatch)
        ));
        fs::remove_dir_all(&root).unwrap();

        let (root, resolver, spec) =
            staged_resolver("RDI1\nruntime/server.oci\nregistry/app:latest\n");
        assert!(matches!(
            resolver.resolve_image(
                &spec,
                ContainerImageSource::Artifact(&PackagePath::parse("runtime/server.oci").unwrap())
            ),
            Err(StagedDockerImageResolverError::InvalidImageReference)
        ));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_symlinked_or_writable_metadata() {
        let root = unique_test_root('i');
        let spec = spec();
        let installation_root = root.join(spec.identity().installation_id().to_string());
        fs::create_dir(&installation_root).unwrap();
        let outside = root.join("outside");
        fs::write(&outside, "RDI1\nruntime/server.oci\nsha256:00\n").unwrap();
        symlink(&outside, installation_root.join(METADATA_FILE)).unwrap();
        let resolver =
            StagedDockerImageResolver::new(StagedDockerImageResolverConfig::new(&root).unwrap());
        assert!(matches!(
            resolver.resolve_image(
                &spec,
                ContainerImageSource::Artifact(&PackagePath::parse("runtime/server.oci").unwrap())
            ),
            Err(StagedDockerImageResolverError::Open(_))
        ));
        fs::remove_file(installation_root.join(METADATA_FILE)).unwrap();
        fs::write(
            installation_root.join(METADATA_FILE),
            format!("RDI1\nruntime/server.oci\nsha256:{}\n", "c".repeat(64)),
        )
        .unwrap();
        fs::set_permissions(
            installation_root.join(METADATA_FILE),
            fs::Permissions::from_mode(0o666),
        )
        .unwrap();
        assert!(matches!(
            resolver.resolve_image(
                &spec,
                ContainerImageSource::Artifact(&PackagePath::parse("runtime/server.oci").unwrap())
            ),
            Err(StagedDockerImageResolverError::MetadataPermissions(0o666))
        ));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pulls_a_registry_service_once_then_uses_the_local_image() {
        let root = unique_test_root('r');
        let script = root.join("docker");
        let marker = root.join("pulled");
        let log = root.join("args.log");
        let digest = "d".repeat(64);
        let source = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\ncase \"$1\" in\n  image) if [ -f {} ]; then echo 'sha256:{}'; exit 0; else exit 1; fi ;;\n  pull) touch {}; exit 0 ;;\n  *) exit 1 ;;\nesac\n",
            log.display(),
            marker.display(),
            digest,
            marker.display()
        );
        fs::write(&script, source).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        let config = StagedDockerImageResolverConfig::new(&root)
            .unwrap()
            .with_docker(&script, Duration::from_secs(5))
            .unwrap();
        let resolver = StagedDockerImageResolver::new(config);
        let service = ContainerService::new(
            RuntimeEntrypointId::parse("app").unwrap(),
            ContainerImageReference::parse(format!("ghcr.io/rumahl/app@sha256:{}", "a".repeat(64)))
                .unwrap(),
        );

        let image = resolver
            .resolve_image(&spec(), ContainerImageSource::Service(&service))
            .unwrap();
        assert_eq!(image.as_str(), format!("sha256:{digest}"));

        let logged = fs::read_to_string(&log).unwrap();
        assert_eq!(
            logged
                .lines()
                .filter(|line| line.starts_with("pull "))
                .count(),
            1
        );

        let image = resolver
            .resolve_image(&spec(), ContainerImageSource::Service(&service))
            .unwrap();
        assert_eq!(image.as_str(), format!("sha256:{digest}"));
        let logged = fs::read_to_string(&log).unwrap();
        assert_eq!(
            logged
                .lines()
                .filter(|line| line.starts_with("pull "))
                .count(),
            1
        );
        fs::remove_dir_all(root).unwrap();
    }
}
