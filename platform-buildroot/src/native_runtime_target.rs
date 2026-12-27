//! Supervisor-side native runtime target.
//!
//! A native app runs inside an unprivileged bubblewrap sandbox: user, mount,
//! PID, IPC, UTS and network namespaces, no capabilities, a read-only host
//! system, a private `/data` directory and no inherited environment. The
//! supervisor never executes the binary directly on the host.

use std::collections::HashMap;
use std::error::Error;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use rumahl_core::{
    AppRuntimeInstallationState, InstallationId, NativeArtifact, RuntimeEntrypointTarget,
    RuntimeKind, native_abi_matches_host,
};
use sha2::{Digest, Sha256};

use crate::native_artifact_importer::{
    NativeArtifactReadError, StagedNativeArtifact, read_staged_native_artifact,
};
use crate::{
    RuntimeControlTarget, RuntimeControlTargetOutcome, RuntimeEndpointAddress,
    RuntimeInstallationSpec,
};

const DATA_SUBDIRECTORY: &str = "native-data";
const DATA_MODE: u32 = 0o770;
const START_TIMEOUT: Duration = Duration::from_secs(2);
const STOP_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(10);
const MAX_FINGERPRINT_INPUT: usize = 1024 * 1024;

/// How one prepared native installation is represented in supervisor memory.
#[derive(Debug, Clone)]
struct NativeInstance {
    fingerprint: String,
    artifact: StagedNativeArtifact,
    data_dir: PathBuf,
    process: Option<NativeProcess>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NativeProcess {
    pid: u32,
    start_time: u64,
}

#[derive(Debug, Clone)]
pub struct NativeRuntimeTargetConfig {
    executable: PathBuf,
    artifact_root: PathBuf,
    apps_root: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeRuntimeTargetConfigError {
    ExecutableMustBeAbsolute,
    ArtifactRootMustBeAbsolute,
    AppsRootMustBeAbsolute,
}

#[derive(Debug)]
pub enum NativeRuntimeTargetError {
    InvalidRuntimeSpec,
    MissingAppStorage,
    ArtifactUnavailable(NativeArtifactReadError),
    AbiMismatch { expected: String, actual: String },
    DataDirectory(io::Error),
    DataDirectoryIsNotDirectory,
    DataDirectoryEscapesAppsRoot,
    DataDirectoryOwnerMismatch { expected: u32, actual: u32 },
    ArtifactRoot(io::Error),
    ArtifactRootIsNotDirectory,
    ArtifactRootOwnerMismatch { expected: u32, actual: u32 },
    ArtifactRootPermissions(u32),
    StatePoisoned,
    Spawn(io::Error),
    Terminate(io::Error),
    StartTimedOut,
    StartFailed(Option<i32>),
    StopTimedOut,
}

/// Supervisor target for native app lifecycles. The process state is memory
/// only: a supervisor restart kills sandbox children (`--die-with-parent`), so
/// the next activation recreates the instance from the signed artifact.
pub struct NativeRuntimeTarget {
    config: NativeRuntimeTargetConfig,
    instances: Mutex<HashMap<InstallationId, NativeInstance>>,
}

impl NativeRuntimeTargetConfig {
    pub fn new(
        executable: impl Into<PathBuf>,
        artifact_root: impl Into<PathBuf>,
    ) -> Result<Self, NativeRuntimeTargetConfigError> {
        let executable = executable.into();
        if !executable.is_absolute() {
            return Err(NativeRuntimeTargetConfigError::ExecutableMustBeAbsolute);
        }
        let artifact_root = artifact_root.into();
        if !artifact_root.is_absolute() {
            return Err(NativeRuntimeTargetConfigError::ArtifactRootMustBeAbsolute);
        }
        Ok(Self {
            executable,
            artifact_root,
            apps_root: None,
        })
    }

    /// Grants native apps a private directory under the same app storage tree
    /// as container apps. Without it native apps fail closed instead of using
    /// an ephemeral or host-writable path.
    pub fn with_apps_root(
        mut self,
        root: impl Into<PathBuf>,
    ) -> Result<Self, NativeRuntimeTargetConfigError> {
        let root = root.into();
        if !root.is_absolute() {
            return Err(NativeRuntimeTargetConfigError::AppsRootMustBeAbsolute);
        }
        self.apps_root = Some(root);
        Ok(self)
    }

    pub fn executable(&self) -> &Path {
        &self.executable
    }

    pub fn artifact_root(&self) -> &Path {
        &self.artifact_root
    }

    pub fn apps_root(&self) -> Option<&Path> {
        self.apps_root.as_deref()
    }
}

impl NativeRuntimeTarget {
    pub fn new(config: NativeRuntimeTargetConfig) -> Self {
        Self {
            config,
            instances: Mutex::new(HashMap::new()),
        }
    }

    pub fn config(&self) -> &NativeRuntimeTargetConfig {
        &self.config
    }

    pub fn probe(&self) -> Result<(), NativeRuntimeTargetError> {
        let metadata = fs::symlink_metadata(&self.config.executable)
            .map_err(NativeRuntimeTargetError::Spawn)?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(NativeRuntimeTargetError::Spawn(io::Error::new(
                io::ErrorKind::InvalidInput,
                "bubblewrap executable is not a regular file",
            )));
        }
        self.validate_artifact_root()?;
        if let Some(root) = self.config.apps_root.as_ref() {
            let metadata =
                fs::symlink_metadata(root).map_err(NativeRuntimeTargetError::DataDirectory)?;
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(NativeRuntimeTargetError::DataDirectoryIsNotDirectory);
            }
        }
        Ok(())
    }

    /// Native installations own an artifact directory even when the process is
    /// not running. The router uses this to avoid sending native lifecycle
    /// calls to the Docker target after a supervisor restart.
    pub fn has_installation(&self, installation_id: InstallationId) -> bool {
        self.instances
            .lock()
            .map(|instances| instances.contains_key(&installation_id))
            .unwrap_or(true)
            || self
                .config
                .artifact_root
                .join(installation_id.to_string())
                .is_dir()
    }

    fn validate_artifact_root(&self) -> Result<(), NativeRuntimeTargetError> {
        let metadata = fs::symlink_metadata(&self.config.artifact_root)
            .map_err(NativeRuntimeTargetError::ArtifactRoot)?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(NativeRuntimeTargetError::ArtifactRootIsNotDirectory);
        }
        let expected = current_uid();
        if metadata.uid() != expected {
            return Err(NativeRuntimeTargetError::ArtifactRootOwnerMismatch {
                expected,
                actual: metadata.uid(),
            });
        }
        let mode = metadata.mode() & 0o777;
        if mode & 0o022 != 0 {
            return Err(NativeRuntimeTargetError::ArtifactRootPermissions(mode));
        }
        Ok(())
    }

    fn ensure_data_directory(
        &self,
        spec: &RuntimeInstallationSpec,
    ) -> Result<PathBuf, NativeRuntimeTargetError> {
        let Some(apps_root) = self.config.apps_root.as_ref() else {
            return Err(NativeRuntimeTargetError::MissingAppStorage);
        };
        let Some(data_dir) = spec.data_dir() else {
            return Err(NativeRuntimeTargetError::MissingAppStorage);
        };
        let root = apps_root
            .canonicalize()
            .map_err(NativeRuntimeTargetError::DataDirectory)?;
        let canonical = data_dir
            .canonicalize()
            .map_err(NativeRuntimeTargetError::DataDirectory)?;
        if !canonical.starts_with(&root) {
            return Err(NativeRuntimeTargetError::DataDirectoryEscapesAppsRoot);
        }
        let parent =
            fs::symlink_metadata(&canonical).map_err(NativeRuntimeTargetError::DataDirectory)?;
        if parent.file_type().is_symlink() || !parent.is_dir() {
            return Err(NativeRuntimeTargetError::DataDirectoryIsNotDirectory);
        }
        let group = fs::symlink_metadata(&root)
            .map_err(NativeRuntimeTargetError::DataDirectory)?
            .gid();
        let directory = canonical.join(DATA_SUBDIRECTORY);
        match fs::create_dir(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(NativeRuntimeTargetError::DataDirectory(error)),
        }
        let metadata =
            fs::symlink_metadata(&directory).map_err(NativeRuntimeTargetError::DataDirectory)?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(NativeRuntimeTargetError::DataDirectoryIsNotDirectory);
        }
        let expected = current_uid();
        if metadata.uid() != expected {
            return Err(NativeRuntimeTargetError::DataDirectoryOwnerMismatch {
                expected,
                actual: metadata.uid(),
            });
        }
        fs::set_permissions(&directory, fs::Permissions::from_mode(DATA_MODE))
            .map_err(NativeRuntimeTargetError::DataDirectory)?;
        chown_group(&directory, group).map_err(NativeRuntimeTargetError::DataDirectory)?;
        Ok(directory)
    }

    fn acquire_artifact(
        &self,
        spec: &RuntimeInstallationSpec,
    ) -> Result<StagedNativeArtifact, NativeRuntimeTargetError> {
        let artifact = native_entrypoint(spec)?;
        let installation_id = spec.identity().installation_id();
        let staged = read_staged_native_artifact(&self.config.artifact_root, installation_id)
            .map_err(NativeRuntimeTargetError::ArtifactUnavailable)?;
        if staged.abi() != artifact.abi() {
            return Err(NativeRuntimeTargetError::AbiMismatch {
                expected: artifact.abi().to_owned(),
                actual: staged.abi().to_owned(),
            });
        }
        if !native_abi_matches_host(staged.abi()) {
            return Err(NativeRuntimeTargetError::AbiMismatch {
                expected: host_abi_label(),
                actual: staged.abi().to_owned(),
            });
        }
        Ok(staged)
    }

    fn state_of(&self, instance: &NativeInstance) -> AppRuntimeInstallationState {
        match instance.process {
            Some(process) if process_is_alive(process) => AppRuntimeInstallationState::Active,
            _ => AppRuntimeInstallationState::Prepared,
        }
    }

    fn terminate(&self, process: NativeProcess) -> Result<(), NativeRuntimeTargetError> {
        if !process_is_alive(process) {
            return Ok(());
        }
        // Only signal the exact process the supervisor started, never a PID
        // that was reused after the original process exited.
        let result = unsafe { libc::kill(process.pid as i32, libc::SIGTERM) };
        if result != 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                return Err(NativeRuntimeTargetError::Terminate(error));
            }
        }
        let deadline = Instant::now() + STOP_TIMEOUT;
        while Instant::now() < deadline {
            if !process_is_alive(process) {
                return Ok(());
            }
            thread::sleep(POLL_INTERVAL);
        }
        if process_is_alive(process) {
            let result = unsafe { libc::kill(process.pid as i32, libc::SIGKILL) };
            if result != 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() != Some(libc::ESRCH) {
                    return Err(NativeRuntimeTargetError::Terminate(error));
                }
            }
        }
        let deadline = Instant::now() + STOP_TIMEOUT;
        while Instant::now() < deadline {
            if !process_is_alive(process) {
                return Ok(());
            }
            thread::sleep(POLL_INTERVAL);
        }
        Err(NativeRuntimeTargetError::StopTimedOut)
    }

    fn spawn(
        &self,
        spec: &RuntimeInstallationSpec,
        instance: &NativeInstance,
    ) -> Result<NativeProcess, NativeRuntimeTargetError> {
        let arguments = sandbox_arguments(spec, instance);
        let mut child = Command::new(&self.config.executable)
            .args(&arguments)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(NativeRuntimeTargetError::Spawn)?;
        let pid = child.id();
        let start_time = match wait_for_start_time(pid) {
            Ok(start_time) => start_time,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        // Give the sandbox one scheduling window to fail its exec. A binary
        // that exits immediately is a failed start, not a running app.
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    return Err(NativeRuntimeTargetError::StartFailed(status.code()));
                }
                Ok(None) => {}
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(NativeRuntimeTargetError::Spawn(error));
                }
            }
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(POLL_INTERVAL);
        }
        // Reaping stays with a small waiter thread. The PID and /proc start
        // time are the identity used for state and signals from here on.
        thread::spawn(move || {
            let mut child = child;
            let _ = child.wait();
        });
        Ok(NativeProcess { pid, start_time })
    }
}

impl RuntimeControlTarget for NativeRuntimeTarget {
    type Error = NativeRuntimeTargetError;

    fn prepare(
        &self,
        spec: RuntimeInstallationSpec,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        let fingerprint = native_fingerprint(&spec)?;
        let installation_id = spec.identity().installation_id();
        let mut instances = self
            .instances
            .lock()
            .map_err(|_| NativeRuntimeTargetError::StatePoisoned)?;
        if let Some(instance) = instances.get(installation_id) {
            if instance.fingerprint != fingerprint {
                return Ok(RuntimeControlTargetOutcome::Conflict);
            }
            return Ok(RuntimeControlTargetOutcome::Accepted {
                state: self.state_of(instance),
                changed: false,
            });
        }
        let artifact = self.acquire_artifact(&spec)?;
        let data_dir = self.ensure_data_directory(&spec)?;
        instances.insert(
            *installation_id,
            NativeInstance {
                fingerprint,
                artifact,
                data_dir,
                process: None,
            },
        );
        Ok(RuntimeControlTargetOutcome::Accepted {
            state: AppRuntimeInstallationState::Prepared,
            changed: true,
        })
    }

    fn activate(
        &self,
        spec: RuntimeInstallationSpec,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        let fingerprint = native_fingerprint(&spec)?;
        let installation_id = spec.identity().installation_id();
        let artifact = self.acquire_artifact(&spec)?;
        let data_dir = self.ensure_data_directory(&spec)?;
        let mut instances = self
            .instances
            .lock()
            .map_err(|_| NativeRuntimeTargetError::StatePoisoned)?;
        let instance = match instances.get_mut(installation_id) {
            Some(instance) => {
                if instance.fingerprint != fingerprint {
                    return Ok(RuntimeControlTargetOutcome::Conflict);
                }
                if let Some(process) = instance.process
                    && process_is_alive(process)
                {
                    return Ok(RuntimeControlTargetOutcome::Accepted {
                        state: AppRuntimeInstallationState::Active,
                        changed: false,
                    });
                }
                instance.artifact = artifact;
                instance.data_dir = data_dir;
                instance
            }
            None => {
                instances.insert(
                    *installation_id,
                    NativeInstance {
                        fingerprint,
                        artifact,
                        data_dir,
                        process: None,
                    },
                );
                instances.get_mut(installation_id).expect("inserted")
            }
        };
        let process = self.spawn(&spec, instance)?;
        instance.process = Some(process);
        Ok(RuntimeControlTargetOutcome::Accepted {
            state: AppRuntimeInstallationState::Active,
            changed: true,
        })
    }

    fn installation_state(
        &self,
        installation_id: InstallationId,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        let mut instances = self
            .instances
            .lock()
            .map_err(|_| NativeRuntimeTargetError::StatePoisoned)?;
        let state = match instances.get(&installation_id) {
            Some(instance) => self.state_of(instance),
            None => AppRuntimeInstallationState::Absent,
        };
        if let Some(instance) = instances.get_mut(&installation_id)
            && instance
                .process
                .is_some_and(|process| !process_is_alive(process))
        {
            instance.process = None;
        }
        Ok(RuntimeControlTargetOutcome::Accepted {
            state,
            changed: false,
        })
    }

    fn endpoint(
        &self,
        _installation_id: InstallationId,
    ) -> Result<Option<RuntimeEndpointAddress>, Self::Error> {
        Ok(None)
    }

    fn owns_installation(&self, installation_id: InstallationId) -> bool {
        self.has_installation(installation_id)
    }

    fn deactivate(
        &self,
        installation_id: InstallationId,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        let mut instances = self
            .instances
            .lock()
            .map_err(|_| NativeRuntimeTargetError::StatePoisoned)?;
        let Some(instance) = instances.get_mut(&installation_id) else {
            return Ok(RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Absent,
                changed: false,
            });
        };
        let Some(process) = instance.process.take() else {
            return Ok(RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Prepared,
                changed: false,
            });
        };
        self.terminate(process)?;
        Ok(RuntimeControlTargetOutcome::Accepted {
            state: AppRuntimeInstallationState::Prepared,
            changed: true,
        })
    }

    fn remove(
        &self,
        installation_id: InstallationId,
    ) -> Result<RuntimeControlTargetOutcome, Self::Error> {
        let mut instances = self
            .instances
            .lock()
            .map_err(|_| NativeRuntimeTargetError::StatePoisoned)?;
        if let Some(instance) = instances.get(&installation_id)
            && self.state_of(instance) == AppRuntimeInstallationState::Active
        {
            return Ok(RuntimeControlTargetOutcome::Rejected);
        }
        let existed = instances.remove(&installation_id).is_some();
        let path = self.config.artifact_root.join(installation_id.to_string());
        let mut changed = existed;
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(NativeRuntimeTargetError::ArtifactRoot(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "native installation directory is not a directory",
                )));
            }
            Ok(_) => {
                fs::remove_dir_all(&path).map_err(NativeRuntimeTargetError::ArtifactRoot)?;
                changed = true;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(NativeRuntimeTargetError::ArtifactRoot(error)),
        }
        Ok(RuntimeControlTargetOutcome::Accepted {
            state: AppRuntimeInstallationState::Absent,
            changed,
        })
    }
}

fn native_entrypoint(
    spec: &RuntimeInstallationSpec,
) -> Result<&NativeArtifact, NativeRuntimeTargetError> {
    if spec.runtime().kind() != RuntimeKind::Native || spec.always_on() {
        return Err(NativeRuntimeTargetError::InvalidRuntimeSpec);
    }
    let mut artifact = None;
    for entrypoint in spec.runtime().entrypoints() {
        match entrypoint.target() {
            RuntimeEntrypointTarget::NativeArtifact(native) => {
                if artifact.replace(native).is_some() {
                    return Err(NativeRuntimeTargetError::InvalidRuntimeSpec);
                }
            }
            _ => return Err(NativeRuntimeTargetError::InvalidRuntimeSpec),
        }
    }
    artifact.ok_or(NativeRuntimeTargetError::InvalidRuntimeSpec)
}

fn native_fingerprint(spec: &RuntimeInstallationSpec) -> Result<String, NativeRuntimeTargetError> {
    let artifact = native_entrypoint(spec)?;
    let mut hasher = Sha256::new();
    let mut total = 0usize;
    let mut hash_field = |value: &str| {
        total = total.saturating_add(value.len());
        hasher.update((value.len() as u64).to_be_bytes());
        hasher.update(value.as_bytes());
    };
    hash_field(&spec.identity().installation_id().to_string());
    hash_field(spec.identity().app_id().as_str());
    hash_field(spec.identity().publisher_id().as_str());
    hash_field(&spec.version().to_string());
    hash_field("native");
    hash_field(if spec.network_egress() {
        "network"
    } else {
        "isolated"
    });
    hash_field(artifact.path().as_str());
    hash_field(artifact.abi());
    if total > MAX_FINGERPRINT_INPUT {
        return Err(NativeRuntimeTargetError::InvalidRuntimeSpec);
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn sandbox_arguments(spec: &RuntimeInstallationSpec, instance: &NativeInstance) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = vec![
        "--unshare-all".into(),
        "--die-with-parent".into(),
        "--new-session".into(),
        "--clearenv".into(),
        "--cap-drop".into(),
        "ALL".into(),
        "--proc".into(),
        "/proc".into(),
        "--dev".into(),
        "/dev".into(),
        "--tmpfs".into(),
        "/tmp".into(),
        "--tmpfs".into(),
        "/run".into(),
        "--dir".into(),
        "/etc".into(),
        "--ro-bind".into(),
        instance.artifact.path().as_os_str().to_owned(),
        "/app/bin".into(),
        "--bind".into(),
        instance.data_dir.as_os_str().to_owned(),
        "/data".into(),
        "--chdir".into(),
        "/data".into(),
        "--setenv".into(),
        "HOME".into(),
        "/data".into(),
        "--setenv".into(),
        "TMPDIR".into(),
        "/tmp".into(),
        "--setenv".into(),
        "PATH".into(),
        "/usr/bin:/bin".into(),
        "--setenv".into(),
        "LANG".into(),
        "C.UTF-8".into(),
        "--setenv".into(),
        "RUMAHL_RUNTIME".into(),
        "native".into(),
        "--setenv".into(),
        "RUMAHL_APP_ID".into(),
        spec.identity().app_id().as_str().into(),
        "--setenv".into(),
        "RUMAHL_INSTALLATION_ID".into(),
        spec.identity().installation_id().to_string().into(),
    ];
    if spec.network_egress() {
        arguments.push("--share-net".into());
    }
    for path in ["/usr", "/lib", "/lib64", "/bin", "/sbin"] {
        let source = Path::new(path);
        let Ok(metadata) = fs::symlink_metadata(source) else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            continue;
        }
        if metadata.is_dir() {
            arguments.push("--ro-bind".into());
            arguments.push(source.as_os_str().to_owned());
            arguments.push(source.as_os_str().to_owned());
        }
    }
    // usr-merged hosts expose /bin and /lib as symlinks; recreate the links so
    // dynamically linked binaries find their interpreter and libraries.
    if fs::symlink_metadata("/bin").is_ok_and(|meta| meta.file_type().is_symlink()) {
        arguments.extend(["--symlink".into(), "usr/bin".into(), "/bin".into()]);
    }
    if fs::symlink_metadata("/sbin").is_ok_and(|meta| meta.file_type().is_symlink()) {
        arguments.extend(["--symlink".into(), "usr/sbin".into(), "/sbin".into()]);
    }
    if fs::symlink_metadata("/lib").is_ok_and(|meta| meta.file_type().is_symlink()) {
        arguments.extend(["--symlink".into(), "usr/lib".into(), "/lib".into()]);
    }
    if fs::symlink_metadata("/lib64").is_ok_and(|meta| meta.file_type().is_symlink()) {
        arguments.extend(["--symlink".into(), "usr/lib64".into(), "/lib64".into()]);
    }
    if Path::new("/etc/ld.so.cache").is_file() {
        arguments.extend([
            "--ro-bind".into(),
            "/etc/ld.so.cache".into(),
            "/etc/ld.so.cache".into(),
        ]);
    }
    if spec.network_egress() {
        for path in ["/etc/resolv.conf", "/etc/hosts", "/etc/nsswitch.conf"] {
            if Path::new(path).is_file() {
                arguments.push("--ro-bind".into());
                arguments.push(path.into());
                arguments.push(path.into());
            }
        }
        // Public trust anchors only; no account or private key material.
        for path in ["/etc/ssl/certs", "/etc/pki/ca-trust"] {
            if Path::new(path).is_dir() {
                arguments.push("--ro-bind".into());
                arguments.push(path.into());
                arguments.push(path.into());
            }
        }
        if Path::new("/etc/ssl/openssl.cnf").is_file() {
            arguments.extend([
                "--ro-bind".into(),
                "/etc/ssl/openssl.cnf".into(),
                "/etc/ssl/openssl.cnf".into(),
            ]);
        }
    }
    arguments.push("--".into());
    arguments.push("/app/bin".into());
    arguments
}

fn wait_for_start_time(pid: u32) -> Result<u64, NativeRuntimeTargetError> {
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        if let Some(start_time) = process_start_time(pid) {
            return Ok(start_time);
        }
        if Instant::now() >= deadline {
            return Err(NativeRuntimeTargetError::StartTimedOut);
        }
        thread::sleep(POLL_INTERVAL);
    }
}

fn process_start_time(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = stat.rsplit_once(')')?.1;
    rest.split_whitespace().nth(19)?.parse().ok()
}

fn process_is_alive(process: NativeProcess) -> bool {
    process_start_time(process.pid) == Some(process.start_time)
}

fn current_uid() -> u32 {
    unsafe { libc::getuid() }
}

fn chown_group(path: &Path, group: u32) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL"))?;
    let result = unsafe { libc::chown(path.as_ptr(), !0 as libc::uid_t, group as libc::gid_t) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn host_abi_label() -> String {
    format!(
        "{}-unknown-linux-{}",
        std::env::consts::ARCH,
        if cfg!(target_env = "musl") {
            "musl"
        } else {
            "gnu"
        }
    )
}

impl fmt::Display for NativeRuntimeTargetConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ExecutableMustBeAbsolute => {
                write!(formatter, "bubblewrap executable path must be absolute")
            }
            Self::ArtifactRootMustBeAbsolute => {
                write!(formatter, "native artifact root must be absolute")
            }
            Self::AppsRootMustBeAbsolute => write!(formatter, "apps root must be absolute"),
        }
    }
}

impl Error for NativeRuntimeTargetConfigError {}

impl fmt::Display for NativeRuntimeTargetError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRuntimeSpec => write!(formatter, "native runtime spec is invalid"),
            Self::MissingAppStorage => {
                write!(formatter, "native app storage is not configured")
            }
            Self::ArtifactUnavailable(error) => {
                write!(formatter, "native artifact is unavailable: {error}")
            }
            Self::AbiMismatch { expected, actual } => {
                write!(
                    formatter,
                    "native ABI mismatch: expected {expected}, found {actual}"
                )
            }
            Self::DataDirectory(error) => {
                write!(formatter, "native data directory failed: {error}")
            }
            Self::DataDirectoryIsNotDirectory => {
                write!(formatter, "native data directory is not a directory")
            }
            Self::DataDirectoryEscapesAppsRoot => {
                write!(formatter, "native data directory escapes the apps root")
            }
            Self::DataDirectoryOwnerMismatch { .. } => {
                write!(formatter, "native data directory has an unexpected owner")
            }
            Self::ArtifactRoot(error) => {
                write!(formatter, "native artifact root failed: {error}")
            }
            Self::ArtifactRootIsNotDirectory => {
                write!(formatter, "native artifact root is not a directory")
            }
            Self::ArtifactRootOwnerMismatch { .. } => {
                write!(formatter, "native artifact root has an unexpected owner")
            }
            Self::ArtifactRootPermissions(mode) => {
                write!(
                    formatter,
                    "native artifact root is writable by others ({mode:o})"
                )
            }
            Self::StatePoisoned => write!(formatter, "native runtime state is unavailable"),
            Self::Spawn(error) => write!(formatter, "native sandbox spawn failed: {error}"),
            Self::Terminate(error) => write!(formatter, "native sandbox stop failed: {error}"),
            Self::StartTimedOut => write!(formatter, "native sandbox did not start"),
            Self::StartFailed(code) => {
                write!(formatter, "native sandbox exited during start ({code:?})")
            }
            Self::StopTimedOut => write!(formatter, "native sandbox did not stop"),
        }
    }
}

impl Error for NativeRuntimeTargetError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::ArtifactUnavailable(error) => Some(error),
            Self::DataDirectory(error)
            | Self::ArtifactRoot(error)
            | Self::Spawn(error)
            | Self::Terminate(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NativeArtifactStore, NativeArtifactStoreConfig, NativeArtifactTarget};
    use rumahl_core::{
        AppIdentity, AppVersion, PackagePath, PublisherId, RuntimeDescriptor, RuntimeEntrypoint,
        RuntimeEntrypointId,
    };

    fn spec(installation: InstallationId) -> RuntimeInstallationSpec {
        let mut runtime = RuntimeDescriptor::native();
        runtime
            .add_entrypoint(RuntimeEntrypoint::native_artifact(
                RuntimeEntrypointId::parse("main").unwrap(),
                NativeArtifact::new(
                    PackagePath::parse("runtime/helper").unwrap(),
                    "x86_64-unknown-linux-gnu",
                )
                .unwrap(),
            ))
            .unwrap();
        RuntimeInstallationSpec::new(
            AppIdentity::new(
                rumahl_core::AppId::parse("com.rumahl.native").unwrap(),
                installation,
                PublisherId::parse("com.rumahl").unwrap(),
            ),
            AppVersion::new(1, 0, 0),
            runtime,
        )
    }

    fn stage(root: &Path, installation: InstallationId) -> StagedNativeArtifact {
        let store =
            NativeArtifactStore::new(NativeArtifactStoreConfig::with_default_limit(root).unwrap());
        store
            .stage_artifact(
                &installation,
                "runtime/helper",
                "x86_64-unknown-linux-gnu",
                &hex(&Sha256::digest(b"binary")),
                b"binary",
            )
            .unwrap()
    }

    fn hex(value: &[u8]) -> String {
        value.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn target(root: &Path, apps: &Path) -> NativeRuntimeTarget {
        NativeRuntimeTarget::new(
            NativeRuntimeTargetConfig::new("/bin/true", root)
                .unwrap()
                .with_apps_root(apps)
                .unwrap(),
        )
    }

    #[test]
    fn rejects_invalid_specs_and_unstaged_artifacts() {
        let directory = tempfile::tempdir().unwrap();
        let apps = tempfile::tempdir().unwrap();
        let apps_root = apps.path().join("apps");
        fs::create_dir(&apps_root).unwrap();
        let installation = InstallationId::new();
        let data = apps_root.join("com.rumahl.native");
        fs::create_dir(&data).unwrap();
        let target = target(directory.path(), &apps_root);
        let spec = spec(installation).with_data_dir(&data);
        assert!(matches!(
            target.prepare(spec.clone()),
            Err(NativeRuntimeTargetError::ArtifactUnavailable(_))
        ));
        let staged = stage(directory.path(), installation);
        assert!(target.prepare(spec).is_ok());
        assert_eq!(
            target.installation_state(installation).unwrap(),
            RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Prepared,
                changed: false,
            }
        );
        assert!(staged.path().is_file());
    }

    #[test]
    fn rejects_an_abi_that_cannot_run_on_this_host() {
        let directory = tempfile::tempdir().unwrap();
        let apps = tempfile::tempdir().unwrap();
        let apps_root = apps.path().join("apps");
        fs::create_dir(&apps_root).unwrap();
        let installation = InstallationId::new();
        let data = apps_root.join("com.rumahl.native");
        fs::create_dir(&data).unwrap();
        let target = target(directory.path(), &apps_root);
        let mut runtime = RuntimeDescriptor::native();
        let foreign = if cfg!(target_arch = "x86_64") {
            "aarch64-unknown-linux-gnu"
        } else {
            "x86_64-unknown-linux-gnu"
        };
        runtime
            .add_entrypoint(RuntimeEntrypoint::native_artifact(
                RuntimeEntrypointId::parse("main").unwrap(),
                NativeArtifact::new(PackagePath::parse("runtime/helper").unwrap(), foreign)
                    .unwrap(),
            ))
            .unwrap();
        let spec = RuntimeInstallationSpec::new(
            AppIdentity::new(
                rumahl_core::AppId::parse("com.rumahl.native").unwrap(),
                installation,
                PublisherId::parse("com.rumahl").unwrap(),
            ),
            AppVersion::new(1, 0, 0),
            runtime,
        )
        .with_data_dir(&data);
        let store = NativeArtifactStore::new(
            NativeArtifactStoreConfig::with_default_limit(directory.path()).unwrap(),
        );
        store
            .stage_artifact(
                &installation,
                "runtime/helper",
                foreign,
                &hex(&Sha256::digest(b"binary")),
                b"binary",
            )
            .unwrap();
        assert!(matches!(
            target.prepare(spec),
            Err(NativeRuntimeTargetError::AbiMismatch { .. })
        ));
    }

    #[test]
    fn stop_and_remove_are_idempotent() {
        let directory = tempfile::tempdir().unwrap();
        let apps = tempfile::tempdir().unwrap();
        let apps_root = apps.path().join("apps");
        fs::create_dir(&apps_root).unwrap();
        let installation = InstallationId::new();
        let data = apps_root.join("com.rumahl.native");
        fs::create_dir(&data).unwrap();
        let target = target(directory.path(), &apps_root);
        let spec = spec(installation).with_data_dir(&data);
        stage(directory.path(), installation);
        target.prepare(spec).unwrap();

        assert_eq!(
            target.remove(installation).unwrap(),
            RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Absent,
                changed: true,
            }
        );
        assert!(!directory.path().join(installation.to_string()).exists());
        assert_eq!(
            target.deactivate(installation).unwrap(),
            RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Absent,
                changed: false,
            }
        );
    }

    #[test]
    fn sandbox_arguments_are_isolated_by_default() {
        let installation = InstallationId::new();
        let spec = spec(installation);
        let instance = NativeInstance {
            fingerprint: "f".repeat(64),
            artifact: StagedNativeArtifact::new(
                "/staged/artifact",
                "a".repeat(64),
                "x86_64-unknown-linux-gnu",
                6,
            ),
            data_dir: PathBuf::from("/apps/com.rumahl.native/native-data"),
            process: None,
        };
        let arguments = sandbox_arguments(&spec, &instance)
            .into_iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(arguments.contains(&"--unshare-all".to_owned()));
        assert!(arguments.contains(&"--die-with-parent".to_owned()));
        assert!(arguments.contains(&"--clearenv".to_owned()));
        assert!(arguments.contains(&"--cap-drop".to_owned()));
        assert!(arguments.contains(&"ALL".to_owned()));
        assert!(!arguments.contains(&"--share-net".to_owned()));
        assert!(!arguments.iter().any(|argument| argument.contains("/home")));
        assert!(
            !arguments
                .iter()
                .any(|argument| argument.contains("docker.sock"))
        );
        assert_eq!(arguments.last().map(String::as_str), Some("/app/bin"));
        assert!(arguments.iter().any(|argument| argument == "/data"));
    }

    #[test]
    fn declared_network_access_is_the_only_way_to_share_the_host_network() {
        let installation = InstallationId::new();
        let spec = spec(installation).with_network_egress(true);
        let instance = NativeInstance {
            fingerprint: "f".repeat(64),
            artifact: StagedNativeArtifact::new(
                "/staged/artifact",
                "a".repeat(64),
                "x86_64-unknown-linux-gnu",
                6,
            ),
            data_dir: PathBuf::from("/apps/com.rumahl.native/native-data"),
            process: None,
        };
        let arguments = sandbox_arguments(&spec, &instance)
            .into_iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(arguments.contains(&"--share-net".to_owned()));
    }

    #[test]
    fn starts_reports_and_stops_a_sandbox_process() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let apps = tempfile::tempdir().unwrap();
        let apps_root = apps.path().join("apps");
        fs::create_dir(&apps_root).unwrap();
        let installation = InstallationId::new();
        let data = apps_root.join("com.rumahl.native");
        fs::create_dir(&data).unwrap();
        // A process that ignores the sandbox arguments is sufficient to
        // exercise the supervisor's PID identity and stop path without a real
        // bwrap (the argument contract is covered separately).
        let executable = apps.path().join("fake-bwrap");
        fs::write(&executable, b"#!/bin/sh\nexec sleep 30\n").unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
        let target = NativeRuntimeTarget::new(
            NativeRuntimeTargetConfig::new(&executable, directory.path())
                .unwrap()
                .with_apps_root(&apps_root)
                .unwrap(),
        );
        let spec = spec(installation).with_data_dir(&data);
        stage(directory.path(), installation);
        target.prepare(spec.clone()).unwrap();
        assert_eq!(
            target.activate(spec).unwrap(),
            RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Active,
                changed: true,
            }
        );
        assert_eq!(
            target.installation_state(installation).unwrap(),
            RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Active,
                changed: false,
            }
        );
        assert_eq!(
            target.deactivate(installation).unwrap(),
            RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Prepared,
                changed: true,
            }
        );
        assert_eq!(
            target.installation_state(installation).unwrap(),
            RuntimeControlTargetOutcome::Accepted {
                state: AppRuntimeInstallationState::Prepared,
                changed: false,
            }
        );
    }

    #[test]
    fn process_identity_detects_a_reused_pid() {
        let mut child = Command::new("/bin/sh")
            .args(["-c", "sleep 10"])
            .spawn()
            .unwrap();
        let start = wait_for_start_time(child.id()).unwrap();
        let process = NativeProcess {
            pid: child.id(),
            start_time: start,
        };
        assert!(process_is_alive(process));
        let _ = child.kill();
        let _ = child.wait();
        assert!(!process_is_alive(process));
        assert!(!process_is_alive(NativeProcess {
            pid: process.pid,
            start_time: start.wrapping_add(1),
        }));
    }
}
