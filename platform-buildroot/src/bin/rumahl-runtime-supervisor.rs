use std::error::Error;
use std::ffi::{CString, OsString};
use std::fmt;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use rumahl_platform_buildroot::{
    DockerImageImporter, DockerImageImporterConfig, DockerImageImporterConfigError,
    DockerRuntimeTarget, DockerRuntimeTargetConfig, DockerRuntimeTargetConfigError,
    DockerRuntimeTargetError, NamespaceRuntimeSecretTarget, NamespaceRuntimeSecretTargetConfig,
    NamespaceRuntimeSecretTargetConfigError, NativeArtifactStore, NativeArtifactStoreConfig,
    NativeArtifactStoreConfigError, NativeRuntimeTarget, NativeRuntimeTargetConfig,
    NativeRuntimeTargetConfigError, NativeRuntimeTargetError, RuntimeTargetRouter,
    StagedDockerImageResolver, StagedDockerImageResolverConfig,
    StagedDockerImageResolverConfigError, StagedDockerImageResolverError, UnixDockerImageServer,
    UnixDockerImageServerConfig, UnixDockerImageServerConfigError, UnixDockerImageServerError,
    UnixNativeArtifactServer, UnixNativeArtifactServerConfig, UnixNativeArtifactServerConfigError,
    UnixNativeArtifactServerError, UnixRuntimeControlServer, UnixRuntimeControlServerConfig,
    UnixRuntimeControlServerConfigError, UnixRuntimeControlServerError, UnixRuntimeSecretServer,
    UnixRuntimeSecretServerConfig, UnixRuntimeSecretServerConfigError,
    UnixRuntimeSecretServerError,
};

const HELP: &str = "\
Usage: rumahl-runtime-supervisor \\
  --docker PATH \\
  --runtime-root PATH \\
  --image-root PATH \\
  --native-root PATH \\
  --native-socket PATH \\
  --bwrap PATH \\
  --network NAME \\
  --instance NAME \\
  --control-socket PATH \\
  --secret-socket PATH \\
  --image-socket PATH \\
  --platform-user NAME
";
const MAX_PASSWD_BUFFER: usize = 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
struct SupervisorArgs {
    docker: PathBuf,
    runtime_root: PathBuf,
    image_root: PathBuf,
    native_root: PathBuf,
    native_socket: PathBuf,
    bwrap: PathBuf,
    network: String,
    instance: String,
    control_socket: PathBuf,
    secret_socket: PathBuf,
    image_socket: PathBuf,
    platform_user: String,
    /// Optional root whose per-app directories are mounted into containers.
    apps_root: Option<PathBuf>,
    /// Optional platform channel directory, mounted read-only into containers.
    channel_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SupervisorArgsError {
    UnknownOption,
    MissingValue,
    DuplicateOption,
    MissingOption(&'static str),
    NonUtf8Value(&'static str),
}

#[derive(Debug)]
enum SupervisorError {
    Arguments(SupervisorArgsError),
    PlatformUserContainsNul,
    PlatformUserLookup(io::Error),
    UnknownPlatformUser,
    ImageResolverConfig(StagedDockerImageResolverConfigError),
    TargetConfig(DockerRuntimeTargetConfigError),
    TargetProbe(DockerRuntimeTargetError<StagedDockerImageResolverError>),
    NativeTargetConfig(NativeRuntimeTargetConfigError),
    NativeTargetProbe(NativeRuntimeTargetError),
    RuntimeRoot(io::Error),
    NativeRoot(io::Error),
    NativeStoreConfig(NativeArtifactStoreConfigError),
    NativeServerConfig(UnixNativeArtifactServerConfigError),
    NativeServerBind(UnixNativeArtifactServerError),
    ServerConfig(UnixRuntimeControlServerConfigError),
    ServerBind(UnixRuntimeControlServerError),
    SecretTargetConfig(NamespaceRuntimeSecretTargetConfigError),
    SecretServerConfig(UnixRuntimeSecretServerConfigError),
    SecretServerBind(UnixRuntimeSecretServerError),
    SecretServerAccept,
    ImageImporterConfig(DockerImageImporterConfigError),
    ImageServerConfig(UnixDockerImageServerConfigError),
    ImageServerBind(UnixDockerImageServerError),
}

fn main() -> ExitCode {
    if std::env::args_os().any(|argument| argument == "--help") {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    match run(std::env::args_os().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rumahl runtime supervisor failed: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: impl IntoIterator<Item = OsString>) -> Result<(), SupervisorError> {
    let args = parse_args(arguments).map_err(SupervisorError::Arguments)?;
    rumahl_platform_buildroot::report_os_event("service-started", "success", Some("supervisor"));
    let platform_uid = user_uid(&args.platform_user)?;
    let image_root = args.image_root;
    let resolver = StagedDockerImageResolver::new(
        StagedDockerImageResolverConfig::new(&image_root)
            .and_then(|config| {
                config.with_docker(&args.docker, std::time::Duration::from_secs(300))
            })
            .map_err(SupervisorError::ImageResolverConfig)?,
    );
    let runtime_root = args.runtime_root;
    // Keep namespaces (and delivered secrets) on the data volume so always-on
    // containers can start after a reboot before any platform request arrives.
    fs::create_dir_all(&runtime_root).map_err(SupervisorError::RuntimeRoot)?;
    mirror_legacy_namespaces(&runtime_root);
    let docker = args.docker;
    let mut target_config =
        DockerRuntimeTargetConfig::new(&docker, &runtime_root, args.network, args.instance)
            .map_err(SupervisorError::TargetConfig)?;
    if let Some(apps_root) = args.apps_root.clone() {
        // App containers run as the platform account so the mounted data
        // directory is writable by the same UID that measures it.
        target_config = target_config
            .with_app_storage(apps_root, platform_uid)
            .map_err(SupervisorError::TargetConfig)?;
    }
    if let Some(channel_dir) = args.channel_dir.clone() {
        target_config = target_config
            .with_channel_dir(channel_dir)
            .map_err(SupervisorError::TargetConfig)?;
    }
    let docker_target = DockerRuntimeTarget::new(target_config, resolver);
    docker_target
        .probe()
        .map_err(SupervisorError::TargetProbe)?;

    ensure_native_root(&args.native_root)?;
    let mut native_config = NativeRuntimeTargetConfig::new(&args.bwrap, &args.native_root)
        .map_err(SupervisorError::NativeTargetConfig)?;
    if let Some(apps_root) = args.apps_root.clone() {
        native_config = native_config
            .with_apps_root(apps_root)
            .map_err(SupervisorError::NativeTargetConfig)?;
    }
    let native_target = NativeRuntimeTarget::new(native_config);
    native_target
        .probe()
        .map_err(SupervisorError::NativeTargetProbe)?;
    let router = RuntimeTargetRouter::new(docker_target, native_target);
    let server_config = UnixRuntimeControlServerConfig::new(&args.control_socket, platform_uid)
        .and_then(|config| config.with_socket_mode(0o660))
        .map_err(SupervisorError::ServerConfig)?;
    let server = Arc::new(
        UnixRuntimeControlServer::bind(server_config, router)
            .map_err(SupervisorError::ServerBind)?,
    );

    let native_store = NativeArtifactStore::new(
        NativeArtifactStoreConfig::with_default_limit(&args.native_root)
            .map_err(SupervisorError::NativeStoreConfig)?,
    );
    let native_server_config =
        UnixNativeArtifactServerConfig::new(&args.native_socket, platform_uid)
            .and_then(|config| config.with_socket_mode(0o660))
            .map_err(SupervisorError::NativeServerConfig)?;
    let native_server = UnixNativeArtifactServer::bind(native_server_config, native_store)
        .map_err(SupervisorError::NativeServerBind)?;

    let secret_target = NamespaceRuntimeSecretTarget::new(
        NamespaceRuntimeSecretTargetConfig::new(&runtime_root)
            .map_err(SupervisorError::SecretTargetConfig)?,
    );
    let secret_server_config = UnixRuntimeSecretServerConfig::new(args.secret_socket, platform_uid)
        .and_then(|config| config.with_socket_mode(0o660))
        .map_err(SupervisorError::SecretServerConfig)?;
    let secret_server = UnixRuntimeSecretServer::bind(secret_server_config, secret_target)
        .map_err(SupervisorError::SecretServerBind)?;

    let image_importer = DockerImageImporter::new(
        DockerImageImporterConfig::with_default_timeout(&docker, &runtime_root, &image_root)
            .map_err(SupervisorError::ImageImporterConfig)?,
    );
    let image_server_config = UnixDockerImageServerConfig::new(args.image_socket, platform_uid)
        .and_then(|config| config.with_socket_mode(0o660))
        .map_err(SupervisorError::ImageServerConfig)?;
    let image_server = Arc::new(
        UnixDockerImageServer::bind(image_server_config, image_importer)
            .map_err(SupervisorError::ImageServerBind)?,
    );

    // Long image pulls and readiness waits block one request. Serve each
    // connection on a small worker pool so starting or inspecting another app
    // never waits behind an unrelated installation.
    for worker in 0..8 {
        let server = Arc::clone(&server);
        std::thread::spawn(move || {
            loop {
                match server.serve_once() {
                    Ok(()) => {}
                    Err(UnixRuntimeControlServerError::Accept(_)) => {
                        eprintln!("runtime supervisor control listener failed");
                        std::process::exit(1);
                    }
                    Err(error) => {
                        if worker == 0 {
                            eprintln!(
                                "runtime supervisor rejected one control request: {error}"
                            );
                        }
                    }
                }
            }
        });
    }

    for worker in 0..4 {
        let image_server = Arc::clone(&image_server);
        std::thread::spawn(move || {
            loop {
                match image_server.serve_once() {
                    Ok(()) => {}
                    Err(UnixDockerImageServerError::Accept(_)) => {
                        eprintln!("runtime supervisor image listener failed");
                        std::process::exit(1);
                    }
                    Err(error) => {
                        if worker == 0 {
                            eprintln!(
                                "runtime supervisor rejected one image request: {error}"
                            );
                        }
                    }
                }
            }
        });
    }

    std::thread::spawn(move || {
        loop {
            match native_server.serve_once() {
                Ok(()) => {}
                Err(UnixNativeArtifactServerError::Accept(_)) => {
                    eprintln!("runtime supervisor native artifact listener failed");
                    std::process::exit(1);
                }
                Err(error) => {
                    eprintln!("runtime supervisor rejected one native artifact request: {error}");
                }
            }
        }
    });

    loop {
        match secret_server.serve_once() {
            Ok(()) => {}
            Err(UnixRuntimeSecretServerError::Accept(_)) => {
                return Err(SupervisorError::SecretServerAccept);
            }
            Err(error) => {
                eprintln!("runtime supervisor rejected one secret request: {error}");
            }
        }
    }
}

/// Containers created before namespaces moved to the data volume still bind
/// `/run/rumahl-runtime-supervisor/<installation>/secrets`. Recreate those
/// compatibility directories (and copy any persisted secret files) so Docker's
/// restart policy can bring old always-on containers back after an upgrade.
fn mirror_legacy_namespaces(runtime_root: &Path) {
    const LEGACY_ROOT: &str = "/run/rumahl-runtime-supervisor";
    let legacy = Path::new(LEGACY_ROOT);
    if runtime_root == legacy || !legacy.is_dir() {
        return;
    }
    let Ok(entries) = fs::read_dir(runtime_root) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let target = legacy.join(entry.file_name());
        if fs::symlink_metadata(&target).is_err() {
            if fs::create_dir(&target).is_err() {
                continue;
            }
            let _ = fs::set_permissions(&target, fs::Permissions::from_mode(0o700));
        }
        let secrets_source = entry.path().join("secrets");
        let secrets_target = target.join("secrets");
        if fs::symlink_metadata(&secrets_target).is_err() {
            if fs::create_dir(&secrets_target).is_err() {
                continue;
            }
            let _ = fs::set_permissions(&secrets_target, fs::Permissions::from_mode(0o755));
        }
        let Ok(files) = fs::read_dir(&secrets_source) else {
            continue;
        };
        for file in files.flatten() {
            if !file.file_type().is_ok_and(|kind| kind.is_file()) {
                continue;
            }
            let destination = secrets_target.join(file.file_name());
            if fs::symlink_metadata(&destination).is_err() {
                let _ = fs::copy(file.path(), destination);
            }
        }
    }
}

fn parse_args(
    arguments: impl IntoIterator<Item = OsString>,
) -> Result<SupervisorArgs, SupervisorArgsError> {
    let mut docker = None;
    let mut runtime_root = None;
    let mut image_root = None;
    let mut native_root = None;
    let mut native_socket = None;
    let mut bwrap = None;
    let mut network = None;
    let mut instance = None;
    let mut control_socket = None;
    let mut secret_socket = None;
    let mut image_socket = None;
    let mut platform_user = None;
    let mut apps_root = None;
    let mut channel_dir = None;
    let mut arguments = arguments.into_iter();

    while let Some(option) = arguments.next() {
        let option = option.to_str().ok_or(SupervisorArgsError::UnknownOption)?;
        let value = arguments.next().ok_or(SupervisorArgsError::MissingValue)?;
        match option {
            "--docker" => set_once(&mut docker, PathBuf::from(value))?,
            "--runtime-root" => set_once(&mut runtime_root, PathBuf::from(value))?,
            "--image-root" => set_once(&mut image_root, PathBuf::from(value))?,
            "--native-root" => set_once(&mut native_root, PathBuf::from(value))?,
            "--native-socket" => set_once(&mut native_socket, PathBuf::from(value))?,
            "--bwrap" => set_once(&mut bwrap, PathBuf::from(value))?,
            "--network" => set_once(
                &mut network,
                value
                    .into_string()
                    .map_err(|_| SupervisorArgsError::NonUtf8Value("--network"))?,
            )?,
            "--instance" => set_once(
                &mut instance,
                value
                    .into_string()
                    .map_err(|_| SupervisorArgsError::NonUtf8Value("--instance"))?,
            )?,
            "--control-socket" => set_once(&mut control_socket, PathBuf::from(value))?,
            "--secret-socket" => set_once(&mut secret_socket, PathBuf::from(value))?,
            "--image-socket" => set_once(&mut image_socket, PathBuf::from(value))?,
            "--platform-user" => set_once(
                &mut platform_user,
                value
                    .into_string()
                    .map_err(|_| SupervisorArgsError::NonUtf8Value("--platform-user"))?,
            )?,
            "--apps-root" => set_once(&mut apps_root, PathBuf::from(value))?,
            "--channel-dir" => set_once(&mut channel_dir, PathBuf::from(value))?,
            _ => return Err(SupervisorArgsError::UnknownOption),
        }
    }

    Ok(SupervisorArgs {
        docker: docker.ok_or(SupervisorArgsError::MissingOption("--docker"))?,
        runtime_root: runtime_root.ok_or(SupervisorArgsError::MissingOption("--runtime-root"))?,
        image_root: image_root.ok_or(SupervisorArgsError::MissingOption("--image-root"))?,
        native_root: native_root.ok_or(SupervisorArgsError::MissingOption("--native-root"))?,
        native_socket: native_socket
            .ok_or(SupervisorArgsError::MissingOption("--native-socket"))?,
        bwrap: bwrap.ok_or(SupervisorArgsError::MissingOption("--bwrap"))?,
        network: network.ok_or(SupervisorArgsError::MissingOption("--network"))?,
        instance: instance.ok_or(SupervisorArgsError::MissingOption("--instance"))?,
        control_socket: control_socket
            .ok_or(SupervisorArgsError::MissingOption("--control-socket"))?,
        secret_socket: secret_socket
            .ok_or(SupervisorArgsError::MissingOption("--secret-socket"))?,
        image_socket: image_socket.ok_or(SupervisorArgsError::MissingOption("--image-socket"))?,
        platform_user: platform_user
            .ok_or(SupervisorArgsError::MissingOption("--platform-user"))?,
        apps_root,
        channel_dir,
    })
}

/// Creates the native artifact directory below the existing supervisor image
/// root. The root itself must already be owned by the runtime account.
fn ensure_native_root(path: &std::path::Path) -> Result<(), SupervisorError> {
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(SupervisorError::NativeRoot(error)),
    }
    let metadata = fs::symlink_metadata(path).map_err(SupervisorError::NativeRoot)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(SupervisorError::NativeRoot(io::Error::new(
            io::ErrorKind::InvalidInput,
            "native artifact root is not a directory",
        )));
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(SupervisorError::NativeRoot)
}

fn set_once<T>(slot: &mut Option<T>, value: T) -> Result<(), SupervisorArgsError> {
    if slot.replace(value).is_some() {
        return Err(SupervisorArgsError::DuplicateOption);
    }
    Ok(())
}

fn user_uid(name: &str) -> Result<u32, SupervisorError> {
    let name = CString::new(name).map_err(|_| SupervisorError::PlatformUserContainsNul)?;
    // SAFETY: `sysconf` has no pointer preconditions.
    let suggested = unsafe { libc::sysconf(libc::_SC_GETPW_R_SIZE_MAX) };
    let mut buffer_length = if suggested > 0 {
        (suggested as usize).clamp(1024, MAX_PASSWD_BUFFER)
    } else {
        16 * 1024
    };

    loop {
        let mut entry = std::mem::MaybeUninit::<libc::passwd>::uninit();
        let mut result = std::ptr::null_mut();
        let mut buffer = vec![0_u8; buffer_length];
        // SAFETY: all pointers reference writable storage for the duration of
        // the call, the name is NUL-terminated, and the buffer length matches.
        let status = unsafe {
            libc::getpwnam_r(
                name.as_ptr(),
                entry.as_mut_ptr(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut result,
            )
        };
        if status == libc::ERANGE && buffer_length < MAX_PASSWD_BUFFER {
            buffer_length = (buffer_length * 2).min(MAX_PASSWD_BUFFER);
            continue;
        }
        if status != 0 {
            return Err(SupervisorError::PlatformUserLookup(
                io::Error::from_raw_os_error(status),
            ));
        }
        if result.is_null() {
            return Err(SupervisorError::UnknownPlatformUser);
        }
        // SAFETY: a non-null result from successful `getpwnam_r` points to the
        // initialized `entry` supplied above.
        return Ok(unsafe { entry.assume_init() }.pw_uid);
    }
}

impl fmt::Display for SupervisorArgsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownOption => write!(f, "unknown command-line option"),
            Self::MissingValue => write!(f, "command-line option is missing its value"),
            Self::DuplicateOption => write!(f, "command-line option was provided more than once"),
            Self::MissingOption(option) => write!(f, "required option {option} is missing"),
            Self::NonUtf8Value(option) => write!(f, "option {option} must contain UTF-8"),
        }
    }
}

impl fmt::Display for SupervisorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Arguments(error) => write!(f, "invalid configuration: {error}"),
            Self::PlatformUserContainsNul => write!(f, "platform user name is invalid"),
            Self::PlatformUserLookup(_) => write!(f, "platform user lookup failed"),
            Self::UnknownPlatformUser => write!(f, "configured platform user does not exist"),
            Self::ImageResolverConfig(_) => write!(f, "staged image resolver configuration failed"),
            Self::TargetConfig(_) => write!(f, "Docker runtime target configuration failed"),
            Self::TargetProbe(_) => write!(f, "Docker runtime target probe failed"),
            Self::NativeTargetConfig(_) => {
                write!(f, "native runtime target configuration failed")
            }
            Self::NativeTargetProbe(_) => write!(f, "native runtime target probe failed"),
            Self::RuntimeRoot(_) => write!(f, "runtime namespace root is unavailable"),
            Self::NativeRoot(_) => write!(f, "native artifact root is unavailable"),
            Self::NativeStoreConfig(_) => {
                write!(f, "native artifact store configuration failed")
            }
            Self::NativeServerConfig(_) => {
                write!(f, "native artifact server configuration failed")
            }
            Self::NativeServerBind(_) => write!(f, "native artifact server startup failed"),
            Self::ServerConfig(_) => write!(f, "runtime control server configuration failed"),
            Self::ServerBind(_) => write!(f, "runtime control server startup failed"),
            Self::SecretTargetConfig(_) => {
                write!(f, "runtime secret target configuration failed")
            }
            Self::SecretServerConfig(_) => {
                write!(f, "runtime secret server configuration failed")
            }
            Self::SecretServerBind(_) => write!(f, "runtime secret server startup failed"),
            Self::SecretServerAccept => write!(f, "runtime secret server accept loop failed"),
            Self::ImageImporterConfig(_) => {
                write!(f, "Docker image importer configuration failed")
            }
            Self::ImageServerConfig(_) => write!(f, "Docker image server configuration failed"),
            Self::ImageServerBind(_) => write!(f, "Docker image server startup failed"),
        }
    }
}

impl Error for SupervisorError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Arguments(error) => Some(error),
            Self::PlatformUserLookup(error) => Some(error),
            Self::ImageResolverConfig(error) => Some(error),
            Self::TargetConfig(error) => Some(error),
            Self::TargetProbe(error) => Some(error),
            Self::NativeTargetConfig(error) => Some(error),
            Self::NativeTargetProbe(error) => Some(error),
            Self::RuntimeRoot(error) => Some(error),
            Self::NativeRoot(error) => Some(error),
            Self::NativeStoreConfig(error) => Some(error),
            Self::NativeServerConfig(error) => Some(error),
            Self::NativeServerBind(error) => Some(error),
            Self::ServerConfig(error) => Some(error),
            Self::ServerBind(error) => Some(error),
            Self::SecretTargetConfig(error) => Some(error),
            Self::SecretServerConfig(error) => Some(error),
            Self::SecretServerBind(error) => Some(error),
            Self::ImageImporterConfig(error) => Some(error),
            Self::ImageServerConfig(error) => Some(error),
            Self::ImageServerBind(error) => Some(error),
            Self::PlatformUserContainsNul
            | Self::UnknownPlatformUser
            | Self::SecretServerAccept => None,
        }
    }
}

impl Error for SupervisorArgsError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete_args() -> Vec<OsString> {
        [
            "--docker",
            "/usr/bin/docker",
            "--runtime-root",
            "/run/rumahl-runtime-supervisor/apps",
            "--image-root",
            "/var/lib/rumahl-runtime-images",
            "--native-root",
            "/var/lib/rumahl-runtime-images/native",
            "--native-socket",
            "/run/rumahl-runtime-supervisor/native.sock",
            "--bwrap",
            "/usr/bin/bwrap",
            "--network",
            "rumahl-apps",
            "--instance",
            "system",
            "--control-socket",
            "/run/rumahl-runtime-supervisor/control.sock",
            "--secret-socket",
            "/run/rumahl-runtime-supervisor/secrets.sock",
            "--image-socket",
            "/run/rumahl-runtime-supervisor/images.sock",
            "--platform-user",
            "rumahl-platform",
        ]
        .into_iter()
        .map(OsString::from)
        .collect()
    }

    #[test]
    fn parses_complete_explicit_configuration() {
        let parsed = parse_args(complete_args()).unwrap();
        assert_eq!(parsed.docker, PathBuf::from("/usr/bin/docker"));
        assert_eq!(parsed.network, "rumahl-apps");
        assert_eq!(parsed.platform_user, "rumahl-platform");
        // App storage is opt-in: without the flag no data directory is mounted.
        assert_eq!(parsed.apps_root, None);
        assert_eq!(parsed.channel_dir, None);
        let mut with_storage = complete_args();
        with_storage.extend([OsString::from("--apps-root"), OsString::from("/data/apps")]);
        assert_eq!(
            parse_args(with_storage).unwrap().apps_root,
            Some(PathBuf::from("/data/apps"))
        );
        let mut with_channel = complete_args();
        with_channel.extend([
            OsString::from("--channel-dir"),
            OsString::from("/run/rumahl-channel"),
        ]);
        assert_eq!(
            parse_args(with_channel).unwrap().channel_dir,
            Some(PathBuf::from("/run/rumahl-channel"))
        );
    }

    #[test]
    fn rejects_missing_unknown_and_duplicate_options() {
        assert_eq!(
            parse_args(Vec::<OsString>::new()).unwrap_err(),
            SupervisorArgsError::MissingOption("--docker")
        );
        assert_eq!(
            parse_args([OsString::from("--other"), OsString::from("value")]).unwrap_err(),
            SupervisorArgsError::UnknownOption
        );
        let mut duplicate = complete_args();
        duplicate.extend([OsString::from("--network"), OsString::from("other")]);
        assert_eq!(
            parse_args(duplicate).unwrap_err(),
            SupervisorArgsError::DuplicateOption
        );
    }

    #[test]
    fn resolves_existing_and_rejects_unknown_users() {
        // Every supported host has the root account, but the returned UID is
        // read through libc rather than assumed by the supervisor.
        assert_eq!(user_uid("root").unwrap(), 0);
        // Host NSS backends can report an absent user as either no entry or
        // a lookup error. Both must reject the configured user; the exact
        // error classification is not portable across build hosts.
        let lookup = user_uid("rumahl-user-that-must-not-exist-7f3e7c73");
        assert!(
            matches!(
                &lookup,
                Err(SupervisorError::UnknownPlatformUser | SupervisorError::PlatformUserLookup(_))
            ),
            "unknown platform user must be rejected"
        );
    }
}
