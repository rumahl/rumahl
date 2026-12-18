//! Per-installation rootfs for an upstream (vendor-downloaded) app.
//!
//! The signed manifest supplies only data: the vendor apt repository, package
//! name, signing key and pinned fingerprint, and the relative executable. The
//! helper script verifies the key, lets apt verify the repository metadata,
//! downloads the package and extracts it with dpkg-deb. No command or
//! Dockerfile is taken from the package.

use std::error::Error;
use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use rumahl_app_packages::{AppDistribution, DistributionKind};
use rumahl_core::InstallationId;

/// How long the vendor helper may run before it is killed.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(900);

#[derive(Debug, Clone)]
pub struct UpstreamInstallerConfig {
    root: PathBuf,
    helper: PathBuf,
    timeout: Duration,
}

impl UpstreamInstallerConfig {
    pub fn new(root: impl Into<PathBuf>, helper: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            helper: helper.into(),
            timeout: INSTALL_TIMEOUT,
        }
    }
}

#[derive(Debug)]
pub enum UpstreamInstallError {
    NotUpstream,
    MissingField(&'static str),
    HelperUnavailable(io::Error),
    HelperFailed { status: Option<i32>, stderr: String },
    MissingExecutable(String),
    Io(io::Error),
}

impl fmt::Display for UpstreamInstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotUpstream => write!(f, "package is not an upstream distribution"),
            Self::MissingField(field) => {
                write!(f, "upstream distribution is missing {field}")
            }
            Self::HelperUnavailable(error) => {
                write!(f, "upstream helper is unavailable: {error}")
            }
            Self::HelperFailed { status, stderr } => {
                write!(
                    f,
                    "upstream helper failed (status {}): {stderr}",
                    status.map_or_else(|| "signal".to_owned(), |code| code.to_string())
                )
            }
            Self::MissingExecutable(path) => {
                write!(f, "vendor package does not contain {path}")
            }
            Self::Io(error) => write!(f, "upstream rootfs I/O failed: {error}"),
        }
    }
}

impl Error for UpstreamInstallError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::HelperUnavailable(error) | Self::Io(error) => Some(error),
            Self::NotUpstream
            | Self::MissingField(_)
            | Self::HelperFailed { .. }
            | Self::MissingExecutable(_) => None,
        }
    }
}

/// Builds the rootfs and the metadata the stream supervisor reads before it
/// starts an upstream app.
pub struct UpstreamInstaller {
    config: UpstreamInstallerConfig,
}

impl UpstreamInstaller {
    pub fn new(config: UpstreamInstallerConfig) -> Self {
        Self { config }
    }

    /// Removes any previous rootfs, runs the vendor helper, and returns the
    /// installation's app directory (containing `rootfs/`, `app-run.sh` and
    /// `upstream.json`).
    pub fn install(
        &self,
        installation: &InstallationId,
        distribution: &AppDistribution,
    ) -> Result<PathBuf, UpstreamInstallError> {
        if distribution.kind() != DistributionKind::Upstream {
            return Err(UpstreamInstallError::NotUpstream);
        }
        let source = distribution
            .source()
            .ok_or(UpstreamInstallError::MissingField("source"))?;
        let package = distribution
            .package()
            .ok_or(UpstreamInstallError::MissingField("package"))?;
        let key = distribution
            .key()
            .ok_or(UpstreamInstallError::MissingField("key"))?;
        let fingerprint = distribution
            .key_fingerprint()
            .ok_or(UpstreamInstallError::MissingField("keyFingerprint"))?;
        let executable = distribution
            .executable()
            .ok_or(UpstreamInstallError::MissingField("executable"))?;

        let app = self.config.root.join(installation.to_string()).join("app");
        if app.exists() {
            fs::remove_dir_all(&app).map_err(UpstreamInstallError::Io)?;
        }
        fs::create_dir_all(&app).map_err(UpstreamInstallError::Io)?;
        let rootfs = app.join("rootfs");

        let mut child = Command::new(&self.config.helper)
            .arg("--source")
            .arg(source)
            .arg("--package")
            .arg(package)
            .arg("--key")
            .arg(key)
            .arg("--fingerprint")
            .arg(fingerprint)
            .arg("--executable")
            .arg(executable)
            .arg("--rootfs")
            .arg(&rootfs)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(UpstreamInstallError::HelperUnavailable)?;
        let deadline = std::time::Instant::now() + self.config.timeout;
        let status = loop {
            match child.try_wait().map_err(UpstreamInstallError::Io)? {
                Some(status) => break status,
                None if std::time::Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(UpstreamInstallError::HelperFailed {
                        status: None,
                        stderr: "upstream helper timed out".to_owned(),
                    });
                }
                None => std::thread::sleep(Duration::from_millis(100)),
            }
        };
        let mut stderr = Vec::new();
        if let Some(mut pipe) = child.stderr.take() {
            let _ = pipe.read_to_end(&mut stderr);
        }
        if let Some(mut pipe) = child.stdout.take() {
            let mut discarded = Vec::new();
            let _ = pipe.read_to_end(&mut discarded);
        }
        if !status.success() {
            return Err(UpstreamInstallError::HelperFailed {
                status: status.code(),
                stderr: bounded_stderr(&stderr),
            });
        }

        let binary = rootfs.join(executable);
        let metadata = fs::symlink_metadata(&binary).map_err(UpstreamInstallError::Io)?;
        if !metadata.file_type().is_file() {
            return Err(UpstreamInstallError::MissingExecutable(
                executable.to_owned(),
            ));
        }

        let run = app.join("app-run.sh");
        fs::write(&run, runner_script(executable)).map_err(UpstreamInstallError::Io)?;
        set_executable(&run).map_err(UpstreamInstallError::Io)?;
        let metadata = serde_json::json!({
            "package": package,
            "source": source,
            "executable": executable,
        });
        fs::write(
            app.join("upstream.json"),
            serde_json::to_vec_pretty(&metadata)
                .map_err(|error| UpstreamInstallError::Io(io::Error::other(error.to_string())))?,
        )
        .map_err(UpstreamInstallError::Io)?;
        set_owner_only(&app).map_err(UpstreamInstallError::Io)?;
        Ok(app)
    }
}

fn bounded_stderr(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    text.chars()
        .rev()
        .take(2000)
        .collect::<String>()
        .chars()
        .rev()
        .collect()
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn runner_script(executable: &str) -> String {
    let here = r#"here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"#;
    let app = shell_quote(executable);
    // Chromium-family browsers draw their own window controls on the Wayland
    // session compositor. Forcing Xwayland hides those controls behind a
    // host titlebar, so prefer the active Wayland socket and leave the default
    // platform otherwise. The guest launcher may also supply --no-sandbox and
    // --password-store=basic through its vendor wrapper.
    let platform = format!(
        r#"case {app} in
  *chrome*|*chromium*|*msedge*|*brave*)
    if [ -n "${{WAYLAND_DISPLAY:-}}" ]; then
      case "${{WAYLAND_DISPLAY}}" in
        /*) wayland_socket="${{WAYLAND_DISPLAY}}" ;;
        *) wayland_socket="${{XDG_RUNTIME_DIR:-/nonexistent}}/${{WAYLAND_DISPLAY}}" ;;
      esac
      if [ -S "$wayland_socket" ]; then
        set -- --ozone-platform=wayland "$@"
      fi
    fi
    ;;
esac"#
    );
    format!(
        "#!/bin/sh\nset -eu\n{here}\n{platform}\nexec \"$here/rootfs/\"{app} --start-maximized \"$@\"\n"
    )
}

fn set_executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(path)?.permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(path, permissions)
}

fn set_owner_only(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = fs::metadata(path)?.permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(path, permissions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rumahl_app_packages::PackageManifest;

    fn distribution() -> AppDistribution {
        let value = serde_json::json!({
            "formatVersion": 1,
            "publisherId": "com.rumahl",
            "app": {
                "appId": "com.rumahl.chrome",
                "version": "1.0.0",
                "displayName": "Chrome",
                "runtime": { "kind": "upstream", "entrypoints": [] },
                "streamPresentation": { "appEntrypoint": "main" },
                "distribution": {
                    "type": "upstream",
                    "redistribution": false,
                    "source": "https://vendor.example/repo/",
                    "package": "browser-stable",
                    "key": "https://vendor.example/key.asc",
                    "keyFingerprint": "EB4C1BFD4F042F6DDDCCEC917721F63BD38B4796",
                    "executable": "opt/browser/browser"
                }
            },
            "files": []
        });
        let manifest = PackageManifest::from_bytes(&serde_json::to_vec(&value).unwrap()).unwrap();
        manifest.app().distribution().cloned().unwrap()
    }

    #[test]
    fn installs_a_rootfs_and_writes_the_launch_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let helper = directory.path().join("helper.sh");
        fs::write(
            &helper,
            "#!/bin/sh\nset -eu\nwhile [ $# -gt 0 ]; do case \"$1\" in --rootfs) rootfs=$2 ;; --executable) exe=$2 ;; esac; shift 2; done\nmkdir -p \"$rootfs/$(dirname \"$exe\")\"\nprintf '#!/bin/sh\\nexit 0\\n' > \"$rootfs/$exe\"\nchmod 0700 \"$rootfs/$exe\"\n",
        )
        .unwrap();
        set_executable(&helper).unwrap();
        let root = directory.path().join("streaming-state");
        let installer = UpstreamInstaller::new(UpstreamInstallerConfig::new(&root, &helper));
        let installation = InstallationId::new();
        let app = installer.install(&installation, &distribution()).unwrap();
        assert!(app.join("rootfs/opt/browser/browser").is_file());
        assert!(app.join("app-run.sh").is_file());
        let runner = fs::read_to_string(app.join("app-run.sh")).unwrap();
        assert!(runner.contains("--ozone-platform=wayland"));
        assert!(!runner.contains("--ozone-platform=x11"));
        assert!(!runner.contains("--no-sandbox"));
        let metadata: serde_json::Value =
            serde_json::from_slice(&fs::read(app.join("upstream.json")).unwrap()).unwrap();
        assert_eq!(metadata["executable"], "opt/browser/browser");
    }

    #[test]
    fn rejects_a_helper_that_does_not_install_the_declared_executable() {
        let directory = tempfile::tempdir().unwrap();
        let helper = directory.path().join("helper.sh");
        fs::write(&helper, "#!/bin/sh\nexit 0\n").unwrap();
        set_executable(&helper).unwrap();
        let installer = UpstreamInstaller::new(UpstreamInstallerConfig::new(
            directory.path().join("state"),
            helper,
        ));
        let error = installer
            .install(&InstallationId::new(), &distribution())
            .unwrap_err();
        assert!(matches!(error, UpstreamInstallError::Io(_)));
    }
}
