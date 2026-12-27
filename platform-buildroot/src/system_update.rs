//! Privileged A/B system-update helper.
//!
//! The host-config broker invokes `/usr/lib/rumahl/system-update` as root. The
//! helper verifies a signed update bundle, writes kernel and root filesystem
//! into the inactive slot, snapshots the state databases for rollback, and
//! arms GRUB's environment. On boot the early boot service either confirms a
//! healthy update or restores the pre-update database snapshot when GRUB falls
//! back to the previous slot. All decisions are based on the GPT partition
//! labels (`boot`, `root-a`, `root-b`) and the running slot passed by GRUB on
//! the kernel command line (`rumahl.slot=A|B`).
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rumahl_app_packages::{SignatureEnvelope, TrustStore};
use rumahl_core::PublisherId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub const UPDATE_PUBLISHER: &str = "com.rumahl";
pub const UPDATE_STATE_DIR: &str = "/var/lib/rumahl-update";
pub const PLATFORM_STATE_DIR: &str = "/var/lib/rumahl";
pub const BOOT_DEVICE: &str = "/dev/disk/by-partlabel/boot";
pub const ROOT_A_DEVICE: &str = "/dev/disk/by-partlabel/root_a";
pub const ROOT_B_DEVICE: &str = "/dev/disk/by-partlabel/root_b";
pub const PLATFORM_BINARY: &str = "/usr/bin/rumahl-platform-service";
pub const OS_VERSION_FILE: &str = "/etc/rumahl/os-version";
pub const CMDLINE_FILE: &str = "/proc/cmdline";
pub const PACKAGE_TRUST_STORE: &str = "/etc/rumahl/package-trust-store.json";
pub const UPDATE_TRUST_STORE: &str = "/etc/rumahl/update-trust-store.json";
pub const GRUB_ENV_SIZE: usize = 1024;
const GRUB_ENV_SIGNATURE: &[u8] = b"# GRUB Environment Block\n";
const BOOT_TRIES: u8 = 3;
const MAX_ARTIFACT_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
const MAX_SIGNATURE_BYTES: u64 = 8 * 1024;
const MAX_KERNEL_BYTES: u64 = 64 * 1024 * 1024;
const WATCHDOG_GRACE_SECONDS: u64 = 180;
const STATE_DATABASES: [&str; 6] = [
    "accounts.sqlite",
    "platform.sqlite",
    "preferences.sqlite",
    "files.sqlite",
    "files-index.sqlite",
    "audit.sqlite",
];

#[derive(Debug, Clone)]
pub struct SystemUpdatePaths {
    pub state_dir: PathBuf,
    pub platform_state_dir: PathBuf,
    pub boot_device: PathBuf,
    pub root_a: PathBuf,
    pub root_b: PathBuf,
    pub trust_store: PathBuf,
    pub platform_binary: PathBuf,
    pub os_version_file: PathBuf,
    pub cmdline_file: PathBuf,
}

impl Default for SystemUpdatePaths {
    fn default() -> Self {
        let trust_store = if Path::new(UPDATE_TRUST_STORE).is_file() {
            PathBuf::from(UPDATE_TRUST_STORE)
        } else {
            PathBuf::from(PACKAGE_TRUST_STORE)
        };
        Self {
            state_dir: PathBuf::from(UPDATE_STATE_DIR),
            platform_state_dir: PathBuf::from(PLATFORM_STATE_DIR),
            boot_device: PathBuf::from(BOOT_DEVICE),
            root_a: PathBuf::from(ROOT_A_DEVICE),
            root_b: PathBuf::from(ROOT_B_DEVICE),
            trust_store,
            platform_binary: PathBuf::from(PLATFORM_BINARY),
            os_version_file: PathBuf::from(OS_VERSION_FILE),
            cmdline_file: PathBuf::from(CMDLINE_FILE),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemUpdateError {
    pub code: String,
    pub detail: String,
}

impl SystemUpdateError {
    fn new(code: &str, detail: impl Into<String>) -> Self {
        Self {
            code: code.to_owned(),
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for SystemUpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.detail.is_empty() {
            f.write_str(&self.code)
        } else {
            write!(f, "{}: {}", self.code, self.detail)
        }
    }
}

impl std::error::Error for SystemUpdateError {}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateManifest {
    format_version: u32,
    version: String,
    channel: String,
    architecture: String,
    schema_version: i64,
    min_schema_version: i64,
    #[serde(default)]
    min_installed_version: Option<String>,
    rootfs: UpdatePayload,
    kernel: UpdatePayload,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdatePayload {
    path: String,
    size: u64,
    raw_size: u64,
    sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SlotState {
    #[serde(default = "default_format_version")]
    pub format_version: u32,
    #[serde(default)]
    pub active_slot: Option<String>,
    #[serde(default)]
    pub pending_slot: Option<String>,
    #[serde(default)]
    pub previous_slot: Option<String>,
    #[serde(default)]
    pub direction: Option<String>,
    #[serde(default)]
    pub tries: u8,
    #[serde(default)]
    pub backup_dir: Option<String>,
    #[serde(default)]
    pub update_version: Option<String>,
    #[serde(default)]
    pub previous_version: Option<String>,
    #[serde(default)]
    pub update_schema: Option<i64>,
    #[serde(default)]
    pub min_schema_version: Option<i64>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub boot_started_at: Option<u64>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub rollback_available: bool,
    #[serde(default)]
    pub slot_versions: BTreeMap<String, String>,
    #[serde(default)]
    pub updated_at: u64,
}

fn default_format_version() -> u32 {
    1
}

impl Default for SlotState {
    fn default() -> Self {
        Self {
            format_version: 1,
            active_slot: None,
            pending_slot: None,
            previous_slot: None,
            direction: None,
            tries: 0,
            backup_dir: None,
            update_version: None,
            previous_version: None,
            update_schema: None,
            min_schema_version: None,
            status: "idle".to_owned(),
            boot_started_at: None,
            last_error: None,
            rollback_available: false,
            slot_versions: BTreeMap::new(),
            updated_at: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    pub fn parse(value: &str) -> Option<Self> {
        let value = value.trim().trim_start_matches(['v', 'V']);
        let core = value.split(['-', '+']).next()?;
        let mut parts = core.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn other_slot(slot: &str) -> String {
    if slot == "A" {
        "B".to_owned()
    } else {
        "A".to_owned()
    }
}

/// Extracts `rumahl.slot=A|B` from a kernel command line.
pub fn running_slot_from_cmdline(cmdline: &str) -> Option<String> {
    cmdline
        .split_whitespace()
        .find_map(|token| token.strip_prefix("rumahl.slot="))
        .map(|value| value.to_ascii_uppercase())
        .filter(|value| value == "A" || value == "B")
}

/// Encodes a standard 1024-byte GRUB environment block.
pub fn encode_grub_env(values: &BTreeMap<String, String>) -> Result<Vec<u8>, SystemUpdateError> {
    let mut block = vec![b'#'; GRUB_ENV_SIZE];
    block[..GRUB_ENV_SIGNATURE.len()].copy_from_slice(GRUB_ENV_SIGNATURE);
    let mut offset = GRUB_ENV_SIGNATURE.len();
    for (name, value) in values {
        if name.is_empty()
            || name.len() > 64
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Err(SystemUpdateError::new(
                "grub-env-invalid",
                "invalid variable name",
            ));
        }
        let mut line = Vec::new();
        line.extend_from_slice(name.as_bytes());
        line.push(b'=');
        for byte in value.bytes() {
            if byte == b'\\' || byte == b'\n' {
                line.push(b'\\');
            }
            if byte == b'\n' {
                line.push(b'n');
            } else {
                line.push(byte);
            }
        }
        line.push(b'\n');
        if offset + line.len() >= GRUB_ENV_SIZE {
            return Err(SystemUpdateError::new(
                "grub-env-too-large",
                "environment block full",
            ));
        }
        block[offset..offset + line.len()].copy_from_slice(&line);
        offset += line.len();
    }
    Ok(block)
}

/// Parses a GRUB environment block; malformed blocks are rejected.
pub fn parse_grub_env(bytes: &[u8]) -> Option<BTreeMap<String, String>> {
    if bytes.len() < GRUB_ENV_SIGNATURE.len()
        || !bytes.starts_with(GRUB_ENV_SIGNATURE)
        || bytes.len() > 64 * 1024
    {
        return None;
    }
    let mut values = BTreeMap::new();
    let mut cursor = GRUB_ENV_SIGNATURE.len();
    while cursor < bytes.len() {
        if bytes[cursor] == b'\r' || bytes[cursor] == b'\n' {
            cursor += 1;
            continue;
        }
        let Some(newline) = bytes[cursor..].iter().position(|byte| *byte == b'\n') else {
            break;
        };
        let end = newline + cursor;
        if bytes[cursor] == b'#' {
            cursor = end + 1;
            continue;
        }
        let line = &bytes[cursor..end];
        let equals = line.iter().position(|byte| *byte == b'=')?;
        let name = std::str::from_utf8(&line[..equals]).ok()?.to_owned();
        let mut value = String::new();
        let mut index = equals + 1;
        while index < line.len() {
            if line[index] == b'\\' && index + 1 < line.len() {
                index += 1;
                value.push(if line[index] == b'n' {
                    '\n'
                } else {
                    line[index] as char
                });
            } else {
                value.push(line[index] as char);
            }
            index += 1;
        }
        values.insert(name, value);
        cursor = end + 1;
    }
    Some(values)
}

fn valid_bundle_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value != "."
        && value != ".."
        && value != "rumahl-update.json"
        && value != "rumahl-update.sig.json"
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn validate_manifest(
    manifest: &UpdateManifest,
    running_version: &Version,
    current_schema: i64,
) -> Result<(), SystemUpdateError> {
    if manifest.format_version != 1 {
        return Err(SystemUpdateError::new(
            "unsupported-bundle",
            "bundle format",
        ));
    }
    if manifest.architecture != "x86_64" {
        return Err(SystemUpdateError::new(
            "wrong-architecture",
            "bundle architecture",
        ));
    }
    if manifest.channel != "stable" && manifest.channel != "beta" {
        return Err(SystemUpdateError::new("unsupported-bundle", "channel"));
    }
    if manifest.schema_version < 1
        || manifest.min_schema_version < 1
        || manifest.min_schema_version > manifest.schema_version
    {
        return Err(SystemUpdateError::new("unsupported-bundle", "schema range"));
    }
    let version = Version::parse(&manifest.version)
        .ok_or_else(|| SystemUpdateError::new("invalid-version", "bundle version"))?;
    if version <= *running_version {
        return Err(SystemUpdateError::new(
            "version-not-newer",
            format!(
                "{} is not newer than {}",
                manifest.version,
                running_version_short(running_version)
            ),
        ));
    }
    if let Some(minimum) = manifest.min_installed_version.as_deref() {
        let minimum = Version::parse(minimum)
            .ok_or_else(|| SystemUpdateError::new("unsupported-bundle", "minimum version"))?;
        if *running_version < minimum {
            return Err(SystemUpdateError::new(
                "intermediate-update-required",
                "install the minimum supported version first",
            ));
        }
    }
    for payload in [&manifest.rootfs, &manifest.kernel] {
        if !valid_bundle_name(&payload.path) {
            return Err(SystemUpdateError::new("unsupported-bundle", "payload path"));
        }
        if payload.size == 0 || payload.size > MAX_ARTIFACT_BYTES {
            return Err(SystemUpdateError::new("unsupported-bundle", "payload size"));
        }
        if payload.raw_size == 0 || payload.raw_size > MAX_ARTIFACT_BYTES {
            return Err(SystemUpdateError::new(
                "unsupported-bundle",
                "payload raw size",
            ));
        }
        if !valid_sha256(&payload.sha256) {
            return Err(SystemUpdateError::new(
                "unsupported-bundle",
                "payload digest",
            ));
        }
    }
    if manifest.rootfs.path == manifest.kernel.path {
        return Err(SystemUpdateError::new(
            "unsupported-bundle",
            "duplicate payload",
        ));
    }
    if manifest.kernel.raw_size > MAX_KERNEL_BYTES {
        return Err(SystemUpdateError::new(
            "kernel-too-large",
            "kernel exceeds image limit",
        ));
    }
    if manifest.schema_version < current_schema {
        return Err(SystemUpdateError::new(
            "schema-downgrade",
            "bundle schema is older than the installed databases",
        ));
    }
    if manifest.min_schema_version > current_schema {
        return Err(SystemUpdateError::new(
            "migration-unsupported",
            format!(
                "bundle needs schema {} but installed databases are schema {}",
                manifest.min_schema_version, current_schema
            ),
        ));
    }
    Ok(())
}

fn running_version_short(version: &Version) -> String {
    format!("{}.{}.{}", version.major, version.minor, version.patch)
}

fn sha256_file(path: &Path) -> Result<String, SystemUpdateError> {
    let mut file =
        File::open(path).map_err(|error| SystemUpdateError::new("io", error.to_string()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| SystemUpdateError::new("io", error.to_string()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn available_space(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut stats) } != 0 {
        return None;
    }
    Some((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
}

fn tool_failure(tool: &str, stderr: &[u8], status: std::process::ExitStatus) -> SystemUpdateError {
    let text = String::from_utf8_lossy(stderr);
    let detail = text.trim();
    let detail = if detail.is_empty() {
        format!("{tool} exited with {status}")
    } else {
        detail.chars().take(300).collect::<String>()
    };
    let (code, prefix) = if detail.contains("No space left on device") {
        ("storage-full", "storage full")
    } else {
        ("bundle-corrupt", "bundle extraction failed")
    };
    SystemUpdateError::new(code, format!("{prefix}: {tool}: {detail}"))
}

pub struct SystemUpdater {
    pub paths: SystemUpdatePaths,
}

impl SystemUpdater {
    pub fn new(paths: SystemUpdatePaths) -> Self {
        Self { paths }
    }

    pub fn production() -> Self {
        Self::new(SystemUpdatePaths::default())
    }

    fn running_slot(&self) -> Option<String> {
        fs::read_to_string(&self.paths.cmdline_file)
            .ok()
            .and_then(|cmdline| running_slot_from_cmdline(&cmdline))
    }

    fn device_for_slot(&self, slot: &str) -> &Path {
        if slot == "A" {
            &self.paths.root_a
        } else {
            &self.paths.root_b
        }
    }

    fn devices_available(&self) -> bool {
        self.paths.boot_device.exists() && self.paths.root_a.exists() && self.paths.root_b.exists()
    }

    fn read_os_version(&self) -> Option<String> {
        fs::read_to_string(&self.paths.os_version_file)
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    }

    fn state_path(&self) -> PathBuf {
        self.paths.state_dir.join("state.json")
    }

    fn load_state(&self) -> Result<SlotState, SystemUpdateError> {
        let path = self.state_path();
        match fs::read(&path) {
            Ok(bytes) => {
                if bytes.len() > 128 * 1024 {
                    return Err(SystemUpdateError::new(
                        "state-invalid",
                        "state file too large",
                    ));
                }
                serde_json::from_slice(&bytes)
                    .map_err(|error| SystemUpdateError::new("state-invalid", error.to_string()))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(SlotState::default()),
            Err(error) => Err(SystemUpdateError::new(
                "state-unavailable",
                error.to_string(),
            )),
        }
    }

    fn save_state(&mut self, state: &mut SlotState) -> Result<(), SystemUpdateError> {
        state.format_version = 1;
        state.updated_at = now_seconds();
        fs::create_dir_all(&self.paths.state_dir)
            .map_err(|error| SystemUpdateError::new("state-unavailable", error.to_string()))?;
        fs::set_permissions(&self.paths.state_dir, fs::Permissions::from_mode(0o700))
            .map_err(|error| SystemUpdateError::new("state-unavailable", error.to_string()))?;
        let _ = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(self.state_path());
        let body = serde_json::to_vec_pretty(state)
            .map_err(|error| SystemUpdateError::new("state-invalid", error.to_string()))?;
        let temporary = self
            .paths
            .state_dir
            .join(format!(".state.json.{}.tmp", std::process::id()));
        let result = (|| -> std::io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&temporary)?;
            file.write_all(&body)?;
            file.sync_all()?;
            fs::rename(&temporary, self.state_path())?;
            if let Ok(directory) = File::open(&self.paths.state_dir) {
                let _ = directory.sync_all();
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result.map_err(|error| SystemUpdateError::new("state-unavailable", error.to_string()))
    }

    fn read_grub_env(&self) -> Option<BTreeMap<String, String>> {
        let temporary = self
            .paths
            .state_dir
            .join(format!(".grubenv.{}.read", std::process::id()));
        let _ = fs::remove_file(&temporary);
        let _ = fs::create_dir_all(&self.paths.state_dir);
        let output = Command::new("mcopy")
            .env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .env("MTOOLS_SKIP_CHECK", "1")
            .arg("-i")
            .arg(&self.paths.boot_device)
            .arg("::/EFI/BOOT/grubenv")
            .arg(&temporary)
            .stdin(Stdio::null())
            .output();
        let parsed = match output {
            Ok(output) if output.status.success() => fs::read(&temporary)
                .ok()
                .and_then(|bytes| parse_grub_env(&bytes)),
            _ => None,
        };
        let _ = fs::remove_file(&temporary);
        parsed
    }

    fn write_grub_env(
        &self,
        pending: Option<&str>,
        fallback: &str,
        tries: u8,
    ) -> Result<(), SystemUpdateError> {
        let mut values = BTreeMap::new();
        if let Some(pending) = pending {
            values.insert("pending".to_owned(), pending.to_owned());
        }
        values.insert("fallback".to_owned(), fallback.to_owned());
        values.insert("tries".to_owned(), tries.to_string());
        let bytes = encode_grub_env(&values)?;
        let temporary = self
            .paths
            .state_dir
            .join(format!(".grubenv.{}.write", std::process::id()));
        fs::create_dir_all(&self.paths.state_dir)
            .map_err(|error| SystemUpdateError::new("io", error.to_string()))?;
        fs::write(&temporary, &bytes)
            .map_err(|error| SystemUpdateError::new("io", error.to_string()))?;
        let output = Command::new("mcopy")
            .env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .env("MTOOLS_SKIP_CHECK", "1")
            .args(["-o", "-i"])
            .arg(&self.paths.boot_device)
            .arg(&temporary)
            .arg("::/EFI/BOOT/grubenv")
            .stdin(Stdio::null())
            .output();
        let _ = fs::remove_file(&temporary);
        match output {
            Ok(output) if output.status.success() => Ok(()),
            Ok(output) => Err(SystemUpdateError::new(
                "boot-config-failed",
                format!(
                    "mcopy grubenv failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            )),
            Err(error) => Err(SystemUpdateError::new(
                "boot-config-failed",
                error.to_string(),
            )),
        }
    }

    fn current_schema_version(&self) -> Result<i64, SystemUpdateError> {
        let mut current = 0_i64;
        for name in STATE_DATABASES {
            let path = self.paths.platform_state_dir.join(name);
            if !path.is_file() {
                continue;
            }
            let version = rumahl_persistence_sqlite::schema_version(&path).map_err(|error| {
                SystemUpdateError::new("state-schema-unavailable", error.to_string())
            })?;
            current = current.max(version);
        }
        Ok(current)
    }

    fn run_platform(&self, arguments: &[&str]) -> Result<(), SystemUpdateError> {
        let output = Command::new(&self.paths.platform_binary)
            .args(arguments)
            .env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .env("RUMAHL_STATE_DIR", &self.paths.platform_state_dir)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| {
                SystemUpdateError::new("platform-command-failed", error.to_string())
            })?;
        if output.status.success() {
            Ok(())
        } else {
            Err(SystemUpdateError::new(
                "platform-command-failed",
                String::from_utf8_lossy(&output.stderr)
                    .trim()
                    .chars()
                    .take(300)
                    .collect::<String>(),
            ))
        }
    }

    fn backup_path(&self, relative: &str) -> Result<PathBuf, SystemUpdateError> {
        let path = Path::new(relative);
        if path.is_absolute()
            || path
                .components()
                .any(|component| !matches!(component, Component::Normal(_)))
        {
            return Err(SystemUpdateError::new("state-invalid", "backup path"));
        }
        Ok(self.paths.state_dir.join(path))
    }

    fn restore_backup(&self, state: &SlotState) -> Result<(), SystemUpdateError> {
        let Some(relative) = state.backup_dir.as_deref() else {
            return Ok(());
        };
        let path = self.backup_path(relative)?;
        if !path.is_dir() {
            return Err(SystemUpdateError::new(
                "backup-missing",
                "pre-update backup is unavailable",
            ));
        }
        let path_text = path
            .to_str()
            .ok_or_else(|| SystemUpdateError::new("backup-missing", "non-UTF-8 backup path"))?;
        self.run_platform(&["restore-databases", path_text])
    }

    fn stop_writers(&self) {
        let _ = Command::new("/usr/bin/systemctl")
            .args([
                "stop",
                "rumahl-platform.service",
                "nginx.service",
                "rumahl-shell.service",
                "rumahl-runtime-supervisor.service",
                "docker.service",
            ])
            .env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    fn schedule_reboot(&self) -> Result<(), SystemUpdateError> {
        let intent = self.paths.platform_state_dir.join("lifecycle");
        if fs::write(&intent, b"restarting").is_ok() {
            let _ = fs::set_permissions(&intent, fs::Permissions::from_mode(0o644));
        }
        let status = Command::new("/usr/bin/systemctl")
            .args(["reboot", "--no-block"])
            .env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|error| SystemUpdateError::new("reboot-failed", error.to_string()))?;
        if status.success() {
            Ok(())
        } else {
            Err(SystemUpdateError::new(
                "reboot-failed",
                "systemctl reboot failed",
            ))
        }
    }

    fn report_install_progress(&self, phase: &str, written: u64, total: u64) {
        if written == 0
            && let Ok(socket) = std::os::unix::net::UnixDatagram::unbound()
        {
            let _ = socket.set_nonblocking(true);
            let message = format!(
                "<6>rumahl-system-update[{}]: phase={phase}",
                std::process::id()
            );
            let _ = socket.send_to(message.as_bytes(), "/run/systemd/journal/dev-log");
        }
        let path = self.paths.state_dir.join("install-progress.json");
        let temporary = self
            .paths
            .state_dir
            .join(format!(".install-progress.{}", Uuid::new_v4()));
        let report = json!({ "phase": phase, "written": written, "total": total });
        let result = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)
            .and_then(|mut file| file.write_all(report.to_string().as_bytes()))
            .and_then(|_| fs::rename(&temporary, path));
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
    }

    pub fn status(&self) -> Value {
        let Some(running) = self.running_slot() else {
            return json!({ "ok": false, "error": "unsupported" });
        };
        if !self.devices_available() {
            return json!({ "ok": false, "error": "unsupported" });
        }
        let state = self.load_state().unwrap_or_default();
        // Status is polled every few seconds by the UI; use the persisted
        // state instead of invoking mtools on each poll. The boot service
        // refreshes `tries` from GRUB once per boot.
        let pending = state.pending_slot.clone();
        let tries = state.tries;
        let current_version = self
            .read_os_version()
            .or_else(|| state.slot_versions.get(&running).cloned())
            .unwrap_or_default();
        let rollback_available = state.rollback_available
            && state.active_slot.as_deref() == Some(running.as_str())
            && state.backup_dir.is_some()
            && state
                .previous_slot
                .as_deref()
                .is_some_and(|slot| slot != running);
        json!({
            "ok": true,
            "activeSlot": running,
            "nextSlot": pending,
            "bootOk": pending.is_none(),
            "bootCount": tries,
            "rollbackArmed": pending.is_some(),
            "updatedVersion": state.update_version,
            "installedVersion": current_version,
            "status": state.status,
            "rollbackAvailable": rollback_available,
            "previousSlot": state.previous_slot,
            "slots": {
                "A": state.slot_versions.get("A"),
                "B": state.slot_versions.get("B"),
            },
            "lastError": state.last_error,
            "installProgress": File::open(self.paths.state_dir.join("install-progress.json")).ok()
                .and_then(|file| serde_json::from_reader::<_, Value>(file.take(1024)).ok()),
        })
    }

    fn create_work_dir(&self) -> Result<PathBuf, SystemUpdateError> {
        fs::create_dir_all(self.paths.state_dir.join("work"))
            .map_err(|error| SystemUpdateError::new("io", error.to_string()))?;
        let path = self
            .paths
            .state_dir
            .join("work")
            .join(Uuid::new_v4().to_string());
        fs::create_dir(&path).map_err(|error| SystemUpdateError::new("io", error.to_string()))?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700))
            .map_err(|error| SystemUpdateError::new("io", error.to_string()))?;
        Ok(path)
    }

    /// Runs `zstd -dc ARTIFACT | tar ARGS` without materialising the
    /// uncompressed tar archive on disk. The intermediate archive was large
    /// enough to expose updates to a full data volume even though the payloads
    /// themselves fit, and a full volume surfaced as "bundle-corrupt".
    fn run_zstd_tar(artifact: &Path, tar_args: &[&str]) -> Result<Vec<u8>, SystemUpdateError> {
        let mut decompressor = Command::new("zstd")
            .args(["-q", "-d", "-c"])
            .arg(artifact)
            .env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    SystemUpdateError::new(
                        "decompressor-unavailable",
                        "the zstd decompressor is not installed",
                    )
                } else {
                    SystemUpdateError::new("bundle-corrupt", format!("zstd: {error}"))
                }
            })?;
        let Some(stdout) = decompressor.stdout.take() else {
            let _ = decompressor.kill();
            let _ = decompressor.wait();
            return Err(SystemUpdateError::new(
                "bundle-corrupt",
                "missing decompressor output",
            ));
        };
        let archive = match Command::new("tar")
            .args(tar_args)
            .env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .stdin(Stdio::from(stdout))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(error) => {
                let _ = decompressor.kill();
                let _ = decompressor.wait();
                return Err(SystemUpdateError::new(
                    "bundle-corrupt",
                    format!("tar: {error}"),
                ));
            }
        };
        let archive_output = archive
            .wait_with_output()
            .map_err(|error| SystemUpdateError::new("bundle-corrupt", format!("tar: {error}")))?;
        let decompressor_output = decompressor
            .wait_with_output()
            .map_err(|error| SystemUpdateError::new("bundle-corrupt", format!("zstd: {error}")))?;
        if !decompressor_output.status.success() {
            return Err(tool_failure(
                "zstd",
                &decompressor_output.stderr,
                decompressor_output.status,
            ));
        }
        if !archive_output.status.success() {
            let stderr = String::from_utf8_lossy(&archive_output.stderr);
            let detail = stderr.trim();
            let detail = if detail.is_empty() {
                format!("tar exited with {}", archive_output.status)
            } else {
                detail.chars().take(300).collect::<String>()
            };
            return Err(SystemUpdateError::new(
                "bundle-corrupt",
                format!("tar: {detail}"),
            ));
        }
        Ok(archive_output.stdout)
    }

    fn extract_bundle(
        &self,
        artifact: &Path,
        work: &Path,
    ) -> Result<(UpdateManifest, Vec<u8>, PathBuf, PathBuf), SystemUpdateError> {
        let metadata = fs::symlink_metadata(artifact)
            .map_err(|error| SystemUpdateError::new("artifact-unavailable", error.to_string()))?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(SystemUpdateError::new(
                "invalid-artifact",
                "artifact must be a regular file",
            ));
        }
        if metadata.len() == 0 || metadata.len() > MAX_ARTIFACT_BYTES {
            return Err(SystemUpdateError::new("invalid-artifact", "artifact size"));
        }
        if !artifact.to_string_lossy().ends_with(".tar.zst") {
            return Err(SystemUpdateError::new("invalid-artifact", "artifact type"));
        }
        let work_text = work
            .to_str()
            .ok_or_else(|| SystemUpdateError::new("io", "non-UTF-8 work path"))?;
        let list = Self::run_zstd_tar(artifact, &["-tf", "-"])?;
        let listing = String::from_utf8(list)
            .map_err(|_| SystemUpdateError::new("bundle-corrupt", "tar listing is not UTF-8"))?;
        let mut entries: Vec<String> = listing
            .lines()
            .map(|line| {
                line.trim_end_matches('\r')
                    .trim_start_matches("./")
                    .to_owned()
            })
            .filter(|line| !line.is_empty())
            .collect();
        if entries.len() != 4 {
            return Err(SystemUpdateError::new(
                "bundle-corrupt",
                format!(
                    "archive must contain exactly four entries (found {})",
                    entries.len()
                ),
            ));
        }
        for entry in &entries {
            // The signed manifest and its detached signature are the two
            // reserved control files; payload names are validated below and
            // again against the signed manifest.
            if entry == "rumahl-update.json" || entry == "rumahl-update.sig.json" {
                continue;
            }
            if !valid_bundle_name(entry) {
                return Err(SystemUpdateError::new(
                    "bundle-corrupt",
                    format!("unsafe archive path: {entry}"),
                ));
            }
        }
        let mut unique = entries.clone();
        unique.sort();
        unique.dedup();
        if unique.len() != entries.len() {
            return Err(SystemUpdateError::new(
                "bundle-corrupt",
                "duplicate archive entries",
            ));
        }
        entries.sort();
        if !entries.iter().any(|entry| entry == "rumahl-update.json")
            || !entries
                .iter()
                .any(|entry| entry == "rumahl-update.sig.json")
        {
            return Err(SystemUpdateError::new(
                "bundle-corrupt",
                "archive manifest is missing",
            ));
        }
        // Every name is now known to be a single safe path component, so the
        // validated entries can be extracted directly into the private work
        // directory without creating an intermediate uncompressed archive.
        Self::run_zstd_tar(
            artifact,
            &[
                "--no-same-owner",
                "--no-same-permissions",
                "-xf",
                "-",
                "-C",
                work_text,
            ],
        )?;
        let manifest_path = work.join("rumahl-update.json");
        let signature_path = work.join("rumahl-update.sig.json");
        for path in [&manifest_path, &signature_path] {
            let metadata = fs::symlink_metadata(path)
                .map_err(|_| SystemUpdateError::new("bundle-corrupt", "manifest missing"))?;
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(SystemUpdateError::new(
                    "bundle-corrupt",
                    "manifest not a file",
                ));
            }
        }
        if fs::metadata(&manifest_path)
            .map_err(|error| SystemUpdateError::new("bundle-corrupt", error.to_string()))?
            .len()
            > MAX_MANIFEST_BYTES
            || fs::metadata(&signature_path)
                .map_err(|error| SystemUpdateError::new("bundle-corrupt", error.to_string()))?
                .len()
                > MAX_SIGNATURE_BYTES
        {
            return Err(SystemUpdateError::new(
                "bundle-corrupt",
                "manifest too large",
            ));
        }
        let manifest_bytes = fs::read(&manifest_path)
            .map_err(|error| SystemUpdateError::new("bundle-corrupt", error.to_string()))?;
        let signature_bytes = fs::read(&signature_path)
            .map_err(|error| SystemUpdateError::new("bundle-corrupt", error.to_string()))?;
        let trust_bytes = fs::read(&self.paths.trust_store).map_err(|_| {
            SystemUpdateError::new("trust-unavailable", "update trust store is unavailable")
        })?;
        let trust = TrustStore::from_bytes(&trust_bytes)
            .map_err(|error| SystemUpdateError::new("trust-invalid", error.to_string()))?;
        let envelope = SignatureEnvelope::from_bytes(&signature_bytes)
            .map_err(|error| SystemUpdateError::new("signature-invalid", error.to_string()))?;
        let publisher = PublisherId::parse(UPDATE_PUBLISHER)
            .map_err(|_| SystemUpdateError::new("signature-invalid", "publisher"))?;
        trust
            .verify_document(&publisher, &envelope, &manifest_bytes)
            .map_err(|error| SystemUpdateError::new("signature-invalid", error.to_string()))?;
        let manifest: UpdateManifest = serde_json::from_slice(&manifest_bytes)
            .map_err(|error| SystemUpdateError::new("unsupported-bundle", error.to_string()))?;
        let mut expected = vec![
            "rumahl-update.json".to_owned(),
            "rumahl-update.sig.json".to_owned(),
            manifest.rootfs.path.clone(),
            manifest.kernel.path.clone(),
        ];
        expected.sort();
        if entries != expected {
            return Err(SystemUpdateError::new(
                "bundle-corrupt",
                "unexpected archive contents",
            ));
        }
        let rootfs_path = work.join(&manifest.rootfs.path);
        let kernel_path = work.join(&manifest.kernel.path);
        for (path, payload) in [
            (&rootfs_path, &manifest.rootfs),
            (&kernel_path, &manifest.kernel),
        ] {
            let metadata = fs::symlink_metadata(path)
                .map_err(|_| SystemUpdateError::new("bundle-corrupt", "payload missing"))?;
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(SystemUpdateError::new(
                    "bundle-corrupt",
                    "payload not a file",
                ));
            }
            if metadata.len() != payload.size {
                return Err(SystemUpdateError::new(
                    "bundle-corrupt",
                    "payload size mismatch",
                ));
            }
            if sha256_file(path)? != payload.sha256 {
                return Err(SystemUpdateError::new(
                    "bundle-corrupt",
                    "payload checksum mismatch",
                ));
            }
        }
        Ok((manifest, manifest_bytes, rootfs_path, kernel_path))
    }

    fn stream_decompress(
        source: &Path,
        destination: &Path,
        expected_bytes: u64,
        mut report: impl FnMut(u64),
    ) -> Result<(), SystemUpdateError> {
        let mut child = Command::new("zstd")
            .args(["-q", "-d", "-c"])
            .arg(source)
            .env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| SystemUpdateError::new("io", error.to_string()))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| SystemUpdateError::new("io", "missing decompressor output"))?;
        let mut target = OpenOptions::new()
            .write(true)
            .open(destination)
            .map_err(|error| SystemUpdateError::new("write-failed", error.to_string()))?;
        let mut buffer = [0_u8; 256 * 1024];
        let mut written = 0_u64;
        let result = (|| -> std::io::Result<()> {
            loop {
                let read = stdout.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                written = written.saturating_add(read as u64);
                if written > expected_bytes {
                    return Err(std::io::Error::other("unexpected payload size"));
                }
                target.write_all(&buffer[..read])?;
                report(written);
            }
            target.sync_all()
        })();
        let output = child
            .wait_with_output()
            .map_err(|error| SystemUpdateError::new("io", error.to_string()))?;
        if let Err(error) = result {
            let code = if error.kind() == std::io::ErrorKind::StorageFull
                || error.raw_os_error() == Some(28)
            {
                "storage-full"
            } else {
                "write-failed"
            };
            return Err(SystemUpdateError::new(code, error.to_string()));
        }
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let detail = stderr.trim();
            let detail = if detail.is_empty() {
                format!("zstd exited with {}", output.status)
            } else {
                detail.chars().take(300).collect::<String>()
            };
            let code = if detail.contains("No space left on device") {
                "storage-full"
            } else {
                "write-failed"
            };
            return Err(SystemUpdateError::new(code, format!("zstd: {detail}")));
        }
        if written != expected_bytes {
            return Err(SystemUpdateError::new(
                "write-failed",
                format!("payload write incomplete ({written}/{expected_bytes})"),
            ));
        }
        Ok(())
    }

    fn write_kernel(
        &self,
        slot: &str,
        source: &Path,
        raw_size: u64,
    ) -> Result<(), SystemUpdateError> {
        let temporary = self.paths.state_dir.join(format!(
            ".kernel.{}.{}",
            std::process::id(),
            slot.to_ascii_lowercase()
        ));
        let _ = fs::remove_file(&temporary);
        {
            let file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&temporary)
                .map_err(|error| SystemUpdateError::new("io", error.to_string()))?;
            drop(file);
        }
        let result = Self::stream_decompress(source, &temporary, raw_size, |_| {});
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
            return result;
        }
        let target = format!("::/bzImage-{}", slot.to_ascii_lowercase());
        let output = Command::new("mcopy")
            .env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .env("MTOOLS_SKIP_CHECK", "1")
            .args(["-o", "-i"])
            .arg(&self.paths.boot_device)
            .arg(&temporary)
            .arg(target)
            .stdin(Stdio::null())
            .output();
        let _ = fs::remove_file(&temporary);
        match output {
            Ok(output) if output.status.success() => Ok(()),
            Ok(output) => Err(SystemUpdateError::new(
                "boot-config-failed",
                format!(
                    "mcopy kernel failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            )),
            Err(error) => Err(SystemUpdateError::new(
                "boot-config-failed",
                error.to_string(),
            )),
        }
    }

    fn block_device_size(path: &Path) -> Result<u64, SystemUpdateError> {
        let metadata = fs::metadata(path)
            .map_err(|error| SystemUpdateError::new("slot-unavailable", error.to_string()))?;
        if metadata.is_file() {
            return Ok(metadata.len());
        }
        let file = File::open(path)
            .map_err(|error| SystemUpdateError::new("slot-unavailable", error.to_string()))?;
        use std::os::unix::io::AsRawFd;
        let mut size: u64 = 0;
        // Linux BLKGETSIZE64: _IOR(0x12, 114, size_t)
        let result = unsafe { libc::ioctl(file.as_raw_fd(), 0x8008_1272, &mut size) };
        if result == 0 && size > 0 {
            Ok(size)
        } else {
            Err(SystemUpdateError::new(
                "slot-unavailable",
                "block device size unavailable",
            ))
        }
    }

    pub fn apply(&mut self, artifact: &Path) -> Result<Value, SystemUpdateError> {
        let running = self.running_slot().ok_or_else(|| {
            SystemUpdateError::new("unsupported", "no A/B slot on the kernel command line")
        })?;
        if !self.devices_available() {
            return Err(SystemUpdateError::new(
                "unsupported",
                "A/B partitions are unavailable",
            ));
        }
        if self
            .paths
            .platform_state_dir
            .join("../rumahl-recovery/restore-pending.json")
            .exists()
        {
            return Err(SystemUpdateError::new(
                "recovery-pending",
                "finish recovery first",
            ));
        }
        let mut state = self.load_state()?;
        if state.pending_slot.is_some() {
            return Err(SystemUpdateError::new(
                "update-in-progress",
                "an update is already pending reboot",
            ));
        }
        let inactive = other_slot(&running);
        let root_device = self.device_for_slot(&inactive).to_path_buf();
        let slot_size = Self::block_device_size(&root_device)?;
        let boot_size = Self::block_device_size(&self.paths.boot_device)?;
        if boot_size < 64 * 1024 * 1024 {
            return Err(SystemUpdateError::new(
                "slot-unavailable",
                "boot partition is too small",
            ));
        }
        let running_version_text = self.read_os_version().ok_or_else(|| {
            SystemUpdateError::new("version-unavailable", "running OS version is missing")
        })?;
        let running_version = Version::parse(&running_version_text).ok_or_else(|| {
            SystemUpdateError::new("version-unavailable", "running OS version is invalid")
        })?;
        let current_schema = self.current_schema_version()?;
        let artifact_size = fs::metadata(artifact)
            .map_err(|error| SystemUpdateError::new("artifact-unavailable", error.to_string()))?
            .len();
        fs::create_dir_all(&self.paths.state_dir)
            .map_err(|error| SystemUpdateError::new("io", error.to_string()))?;
        if let Some(free) = available_space(&self.paths.state_dir)
            && free < artifact_size.saturating_add(128 * 1024 * 1024)
        {
            return Err(SystemUpdateError::new(
                "storage-full",
                format!("not enough free storage to unpack the update ({free} bytes available)"),
            ));
        }
        let work = self.create_work_dir()?;
        self.report_install_progress("verifying", 0, 0);
        let result = (|| -> Result<Value, SystemUpdateError> {
            let (manifest, _manifest_bytes, rootfs_path, kernel_path) =
                self.extract_bundle(artifact, &work)?;
            validate_manifest(&manifest, &running_version, current_schema)?;
            if manifest.rootfs.raw_size > slot_size {
                return Err(SystemUpdateError::new(
                    "payload-too-large",
                    "root filesystem does not fit the slot",
                ));
            }
            if manifest.kernel.raw_size > MAX_KERNEL_BYTES {
                return Err(SystemUpdateError::new(
                    "kernel-too-large",
                    "kernel exceeds image limit",
                ));
            }
            // Persist a fresh pre-update database snapshot. It stays available
            // until the next update is applied so both automatic and manual
            // rollback can restore the previous slot's schema state.
            let backup_id = Uuid::new_v4().to_string();
            let backup_relative = format!("backups/{backup_id}");
            let backup_path = self.paths.state_dir.join(&backup_relative);
            fs::create_dir_all(&backup_path)
                .map_err(|error| SystemUpdateError::new("backup-failed", error.to_string()))?;
            fs::set_permissions(&backup_path, fs::Permissions::from_mode(0o700))
                .map_err(|error| SystemUpdateError::new("backup-failed", error.to_string()))?;
            let backup_text = backup_path
                .to_str()
                .ok_or_else(|| SystemUpdateError::new("backup-failed", "non-UTF-8 backup path"))?;
            self.report_install_progress("backing-up", 0, 0);
            if let Err(error) = self.run_platform(&["backup-databases", backup_text]) {
                let _ = fs::remove_dir_all(&backup_path);
                return Err(error);
            }
            let total = manifest.rootfs.raw_size;
            self.report_install_progress("writing", 0, total);
            let mut last_report = std::time::Instant::now();
            if let Err(error) =
                Self::stream_decompress(&rootfs_path, &root_device, total, |written| {
                    if written == total || last_report.elapsed() >= Duration::from_secs(1) {
                        self.report_install_progress("writing", written, total);
                        last_report = std::time::Instant::now();
                    }
                })
            {
                let _ = fs::remove_dir_all(&backup_path);
                return Err(error);
            }
            self.report_install_progress("finalizing", 0, 0);
            if let Err(error) = self.write_kernel(&inactive, &kernel_path, manifest.kernel.raw_size)
            {
                let _ = fs::remove_dir_all(&backup_path);
                return Err(error);
            }
            if let Err(error) = self.write_grub_env(Some(&inactive), &running, BOOT_TRIES) {
                let _ = fs::remove_dir_all(&backup_path);
                return Err(error);
            }
            state.active_slot = Some(running.clone());
            state.pending_slot = Some(inactive.clone());
            state.previous_slot = Some(running.clone());
            state.direction = Some("apply".to_owned());
            state.tries = BOOT_TRIES;
            state.backup_dir = Some(backup_relative.clone());
            state.update_version = Some(manifest.version.clone());
            state.previous_version = Some(running_version_text.clone());
            state.update_schema = Some(manifest.schema_version);
            state.min_schema_version = Some(manifest.min_schema_version);
            state.status = "pending".to_owned();
            state.boot_started_at = None;
            state.last_error = None;
            state.rollback_available = false;
            state
                .slot_versions
                .insert(running.clone(), running_version_text.clone());
            self.save_state(&mut state)?;
            // Older snapshots can no longer be reached once the inactive slot
            // has been rewritten, so keep only the fresh one.
            let backups = self.paths.state_dir.join("backups");
            if let Ok(entries) = fs::read_dir(&backups) {
                for entry in entries.flatten() {
                    if entry.path() != backup_path {
                        let _ = fs::remove_dir_all(entry.path());
                    }
                }
            }
            Ok(json!({
                "ok": true,
                "version": manifest.version,
                "slot": inactive,
                "rebootRequired": true,
            }))
        })();
        let _ = fs::remove_file(self.paths.state_dir.join("install-progress.json"));
        let _ = fs::remove_dir_all(&work);
        result
    }

    pub fn confirm(&mut self) -> Result<Value, SystemUpdateError> {
        let running = self
            .running_slot()
            .ok_or_else(|| SystemUpdateError::new("unsupported", "no A/B slot"))?;
        let mut state = self.load_state()?;
        if state.pending_slot.as_deref() == Some(running.as_str())
            && state.direction.as_deref() == Some("apply")
        {
            state.active_slot = Some(running.clone());
            state.pending_slot = None;
            state.direction = None;
            state.tries = 0;
            state.boot_started_at = None;
            state.last_error = None;
            state.status = "confirmed".to_owned();
            if let Some(version) = state.update_version.clone() {
                state.slot_versions.insert(running.clone(), version.clone());
            }
            state.rollback_available = state.previous_slot.as_deref() != Some(running.as_str())
                && state.backup_dir.is_some();
            self.write_grub_env(None, &running, 0)?;
            self.save_state(&mut state)?;
            Ok(json!({ "ok": true, "confirmed": true, "slot": running }))
        } else {
            Ok(json!({ "ok": true, "confirmed": false, "slot": running }))
        }
    }

    pub fn boot_prepare(&mut self) -> Result<Value, SystemUpdateError> {
        let running = self
            .running_slot()
            .ok_or_else(|| SystemUpdateError::new("unsupported", "no A/B slot"))?;
        let mut state = self.load_state()?;
        let mut changed_grub = false;
        if let Some(pending) = state.pending_slot.clone() {
            if pending == running {
                if state.direction.as_deref() == Some("rollback") {
                    self.restore_backup(&state)?;
                    state.active_slot = Some(running.clone());
                    state.pending_slot = None;
                    state.previous_slot = None;
                    state.direction = None;
                    state.tries = 0;
                    state.boot_started_at = None;
                    state.status = "rolled-back".to_owned();
                    state.rollback_available = false;
                    if let Some(version) = self.read_os_version() {
                        state.slot_versions.insert(running.clone(), version);
                    }
                    changed_grub = true;
                } else {
                    state.status = "pending".to_owned();
                    state.boot_started_at = Some(now_seconds());
                    if let Some(tries) = self
                        .read_grub_env()
                        .and_then(|env| env.get("tries").and_then(|value| value.parse::<u8>().ok()))
                    {
                        state.tries = tries;
                    }
                }
            } else {
                // GRUB exhausted the boot attempts and selected the fallback
                // slot. Restore the pre-update database snapshot before the
                // platform service on the old slot opens them.
                self.restore_backup(&state)?;
                state.active_slot = Some(running.clone());
                state.pending_slot = None;
                state.previous_slot = None;
                state.direction = None;
                state.tries = 0;
                state.boot_started_at = None;
                state.status = "rolled-back".to_owned();
                state.last_error = Some("boot-failed".to_owned());
                state.rollback_available = false;
                if let Some(version) = self.read_os_version() {
                    state.slot_versions.insert(running.clone(), version);
                }
                changed_grub = true;
            }
        } else {
            if state.active_slot.as_deref() != Some(running.as_str()) {
                state.active_slot = Some(running.clone());
                changed_grub = true;
            }
            if let Some(version) = self.read_os_version()
                && state.slot_versions.get(&running) != Some(&version)
            {
                state.slot_versions.insert(running.clone(), version);
            }
        }
        let grub_matches = self.read_grub_env().is_some_and(|env| {
            env.get("pending").is_none_or(|value| value.is_empty())
                && env.get("fallback").map(String::as_str) == Some(running.as_str())
                && env.get("tries").map(String::as_str) == Some("0")
        });
        if changed_grub || (!grub_matches && state.pending_slot.is_none()) {
            self.write_grub_env(None, &running, 0)?;
        }
        self.save_state(&mut state)?;
        Ok(json!({
            "ok": true,
            "slot": running,
            "status": state.status,
            "rolledBack": state.status == "rolled-back",
        }))
    }

    pub fn watchdog(&mut self) -> Result<Value, SystemUpdateError> {
        let running = self
            .running_slot()
            .ok_or_else(|| SystemUpdateError::new("unsupported", "no A/B slot"))?;
        let mut state = self.load_state()?;
        if state.status != "pending"
            || state.pending_slot.as_deref() != Some(running.as_str())
            || state.direction.as_deref() != Some("apply")
        {
            return Ok(json!({ "ok": true, "action": "none" }));
        }
        let now = now_seconds();
        let Some(started) = state.boot_started_at else {
            state.boot_started_at = Some(now);
            self.save_state(&mut state)?;
            return Ok(json!({ "ok": true, "action": "arming" }));
        };
        let grace = std::env::var("RUMAHL_UPDATE_WATCHDOG_SECONDS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(WATCHDOG_GRACE_SECONDS);
        if now.saturating_sub(started) < grace {
            return Ok(json!({ "ok": true, "action": "waiting" }));
        }
        self.stop_writers();
        self.restore_backup(&state)?;
        let fallback = state
            .previous_slot
            .clone()
            .or_else(|| state.active_slot.clone())
            .unwrap_or_else(|| other_slot(&running));
        state.active_slot = Some(fallback.clone());
        state.pending_slot = None;
        state.previous_slot = None;
        state.direction = None;
        state.tries = 0;
        state.boot_started_at = None;
        state.status = "rolled-back".to_owned();
        state.last_error = Some("health-timeout".to_owned());
        state.rollback_available = false;
        self.write_grub_env(None, &fallback, 0)?;
        self.save_state(&mut state)?;
        self.schedule_reboot()?;
        Ok(json!({ "ok": true, "action": "rolled-back", "slot": fallback }))
    }

    pub fn rollback(&mut self) -> Result<Value, SystemUpdateError> {
        let running = self
            .running_slot()
            .ok_or_else(|| SystemUpdateError::new("unsupported", "no A/B slot"))?;
        if !self.devices_available() {
            return Err(SystemUpdateError::new(
                "unsupported",
                "A/B partitions are unavailable",
            ));
        }
        let mut state = self.load_state()?;
        if state.pending_slot.is_some() {
            return Err(SystemUpdateError::new(
                "update-in-progress",
                "reboot to finish the pending update",
            ));
        }
        let Some(previous) = state
            .previous_slot
            .clone()
            .filter(|slot| slot != &running && (slot == "A" || slot == "B"))
        else {
            return Err(SystemUpdateError::new(
                "rollback-unavailable",
                "no previous slot is available",
            ));
        };
        if !state.rollback_available || state.backup_dir.is_none() {
            return Err(SystemUpdateError::new(
                "rollback-unavailable",
                "no pre-update backup is available",
            ));
        }
        state.pending_slot = Some(previous.clone());
        state.direction = Some("rollback".to_owned());
        state.tries = BOOT_TRIES;
        state.status = "rollback-pending".to_owned();
        state.boot_started_at = None;
        state.last_error = None;
        state.rollback_available = false;
        self.write_grub_env(Some(&previous), &running, BOOT_TRIES)?;
        self.save_state(&mut state)?;
        // The rollback is armed for the next boot; the administrator restarts
        // rumahl OS explicitly from the update screen.
        Ok(json!({
            "ok": true,
            "slot": previous,
            "rebootRequired": true,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_exposes_the_current_install_phase_and_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let device = directory.path().join("slot");
        let cmdline = directory.path().join("cmdline");
        fs::write(&device, []).unwrap();
        fs::write(&cmdline, "rumahl.slot=A").unwrap();
        let updater = SystemUpdater::new(SystemUpdatePaths {
            state_dir: directory.path().to_path_buf(),
            boot_device: device.clone(),
            root_a: device.clone(),
            root_b: device,
            cmdline_file: cmdline,
            os_version_file: directory.path().join("version"),
            ..SystemUpdatePaths::default()
        });
        assert!(updater.status()["installProgress"].is_null());
        updater.report_install_progress("writing", 4096, 16384);
        assert_eq!(
            updater.status()["installProgress"],
            json!({ "phase": "writing", "written": 4096, "total": 16384 })
        );
        updater.report_install_progress("finalizing", 0, 0);
        assert_eq!(updater.status()["installProgress"]["phase"], "finalizing");
    }

    fn manifest(version: &str, schema: i64, minimum: i64) -> UpdateManifest {
        UpdateManifest {
            format_version: 1,
            version: version.to_owned(),
            channel: "stable".to_owned(),
            architecture: "x86_64".to_owned(),
            schema_version: schema,
            min_schema_version: minimum,
            min_installed_version: None,
            rootfs: UpdatePayload {
                path: "rootfs.ext4.zst".to_owned(),
                size: 100,
                raw_size: 1024,
                sha256: "a".repeat(64),
            },
            kernel: UpdatePayload {
                path: "bzImage.zst".to_owned(),
                size: 50,
                raw_size: 128,
                sha256: "b".repeat(64),
            },
        }
    }

    #[test]
    fn command_line_slot_parsing_is_strict() {
        assert_eq!(
            running_slot_from_cmdline("root=PARTUUID=x rumahl.slot=b ro"),
            Some("B".to_owned())
        );
        assert_eq!(running_slot_from_cmdline("root=/dev/sda2"), None);
        assert_eq!(running_slot_from_cmdline("rumahl.slot=C"), None);
    }

    #[test]
    fn grub_environment_block_round_trips_and_rejects_overflow() {
        let mut values = BTreeMap::new();
        values.insert("pending".to_owned(), "B".to_owned());
        values.insert("fallback".to_owned(), "A".to_owned());
        values.insert("tries".to_owned(), "3".to_owned());
        let block = encode_grub_env(&values).unwrap();
        assert_eq!(block.len(), GRUB_ENV_SIZE);
        assert_eq!(parse_grub_env(&block).unwrap(), values);
        // grub-editenv writes a warning comment line before variables.
        let mut with_warning = b"# GRUB Environment Block\n# WARNING: comment\n".to_vec();
        with_warning.extend_from_slice(b"fallback=A\ntries=0\n");
        while with_warning.len() < GRUB_ENV_SIZE {
            with_warning.push(b'#');
        }
        let parsed = parse_grub_env(&with_warning).unwrap();
        assert_eq!(parsed.get("fallback").map(String::as_str), Some("A"));
        assert_eq!(parsed.get("tries").map(String::as_str), Some("0"));
        let mut huge = BTreeMap::new();
        huge.insert("pending".to_owned(), "x".repeat(2000));
        assert!(encode_grub_env(&huge).is_err());
    }

    #[test]
    fn manifest_validation_guards_versions_and_schema() {
        let running = Version::parse("1.2.0").unwrap();
        validate_manifest(&manifest("1.2.1", 2, 2), &running, 2).unwrap();
        validate_manifest(&manifest("2.0.0", 3, 2), &running, 2).unwrap();
        assert_eq!(
            validate_manifest(&manifest("1.2.0", 2, 2), &running, 2)
                .unwrap_err()
                .code,
            "version-not-newer"
        );
        assert_eq!(
            validate_manifest(&manifest("1.2.1", 1, 1), &running, 2)
                .unwrap_err()
                .code,
            "schema-downgrade"
        );
        assert_eq!(
            validate_manifest(&manifest("2.0.0", 3, 3), &running, 2)
                .unwrap_err()
                .code,
            "migration-unsupported"
        );
        let mut too_large = manifest("2.0.0", 3, 2);
        too_large.kernel.raw_size = MAX_KERNEL_BYTES + 1;
        assert_eq!(
            validate_manifest(&too_large, &running, 2).unwrap_err().code,
            "kernel-too-large"
        );
    }

    #[test]
    fn versions_compare_numerically() {
        assert!(Version::parse("1.10.0").unwrap() > Version::parse("1.9.0").unwrap());
        assert!(Version::parse("v2.0").is_none());
        assert_eq!(
            Version::parse("1.2.3-beta.1").unwrap(),
            Version::parse("1.2.3").unwrap()
        );
    }

    #[test]
    fn signed_bundle_extraction_verifies_manifest_and_payloads() {
        if Command::new("zstd").arg("--version").output().is_err() {
            return;
        }
        use rumahl_app_packages::{GeneratedKey, KeyStore, trust_store_json};
        let directory = tempfile::tempdir().unwrap();
        let work = directory.path().join("work");
        std::fs::create_dir(&work).unwrap();
        let rootfs = directory.path().join("rootfs.ext2");
        let kernel = directory.path().join("bzImage");
        std::fs::write(&rootfs, vec![0x55_u8; 4096]).unwrap();
        std::fs::write(&kernel, vec![0xaa_u8; 512]).unwrap();
        let rootfs_zst = work.join("rootfs.ext4.zst");
        let kernel_zst = work.join("bzImage.zst");
        for (source, target) in [(&rootfs, &rootfs_zst), (&kernel, &kernel_zst)] {
            let output = Command::new("zstd")
                .args(["-q", "-3", "-f", "-o"])
                .arg(target)
                .arg(source)
                .output()
                .unwrap();
            assert!(output.status.success());
        }
        let manifest = UpdateManifest {
            format_version: 1,
            version: "1.3.0".to_owned(),
            channel: "stable".to_owned(),
            architecture: "x86_64".to_owned(),
            schema_version: 2,
            min_schema_version: 2,
            min_installed_version: Some("1.0.0".to_owned()),
            rootfs: UpdatePayload {
                path: "rootfs.ext4.zst".to_owned(),
                size: std::fs::metadata(&rootfs_zst).unwrap().len(),
                raw_size: 4096,
                sha256: sha256_file(&rootfs_zst).unwrap(),
            },
            kernel: UpdatePayload {
                path: "bzImage.zst".to_owned(),
                size: std::fs::metadata(&kernel_zst).unwrap().len(),
                raw_size: 512,
                sha256: sha256_file(&kernel_zst).unwrap(),
            },
        };
        let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
        let generated = GeneratedKey::generate("test-update-key").unwrap();
        let keystore = KeyStore::new("test-update-key", *generated.seed()).unwrap();
        let signature = keystore.sign_bytes(&manifest_bytes).unwrap();
        std::fs::write(work.join("rumahl-update.json"), &manifest_bytes).unwrap();
        std::fs::write(work.join("rumahl-update.sig.json"), &signature).unwrap();
        let archive = directory.path().join("bundle.tar");
        let output = Command::new("tar")
            .current_dir(&work)
            .args([
                "--create",
                "--file",
                archive.to_str().unwrap(),
                "rumahl-update.json",
                "rumahl-update.sig.json",
                "rootfs.ext4.zst",
                "bzImage.zst",
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        let bundle = directory.path().join("rumahl-update-1.3.0.tar.zst");
        let output = Command::new("zstd")
            .args(["-q", "-f", "-o"])
            .arg(&bundle)
            .arg(&archive)
            .output()
            .unwrap();
        assert!(output.status.success());
        let trust_store = directory.path().join("trust.json");
        std::fs::write(
            &trust_store,
            trust_store_json("test-update-key", "com.rumahl", &generated.public_key()).to_string(),
        )
        .unwrap();
        let updater = SystemUpdater::new(SystemUpdatePaths {
            state_dir: directory.path().join("update-state"),
            platform_state_dir: directory.path().join("platform-state"),
            boot_device: directory.path().join("boot"),
            root_a: directory.path().join("root-a"),
            root_b: directory.path().join("root-b"),
            trust_store,
            platform_binary: PathBuf::from("/bin/false"),
            os_version_file: directory.path().join("os-version"),
            cmdline_file: directory.path().join("cmdline"),
        });
        let extract_dir = directory.path().join("extract");
        std::fs::create_dir(&extract_dir).unwrap();
        let (parsed, _, rootfs_path, kernel_path) =
            updater.extract_bundle(&bundle, &extract_dir).unwrap();
        assert_eq!(parsed.version, "1.3.0");
        // Extraction stages the compressed payloads; applying them to a slot
        // streams the decompressed bytes separately.
        assert_eq!(
            std::fs::read(&rootfs_path).unwrap(),
            std::fs::read(&rootfs_zst).unwrap()
        );
        assert_eq!(
            std::fs::read(&kernel_path).unwrap(),
            std::fs::read(&kernel_zst).unwrap()
        );
        let raw_rootfs = directory.path().join("raw-rootfs");
        let raw_kernel = directory.path().join("raw-kernel");
        File::create(&raw_rootfs).unwrap();
        File::create(&raw_kernel).unwrap();
        SystemUpdater::stream_decompress(&rootfs_path, &raw_rootfs, 4096, |_| {}).unwrap();
        SystemUpdater::stream_decompress(&kernel_path, &raw_kernel, 512, |_| {}).unwrap();
        assert_eq!(std::fs::read(&raw_rootfs).unwrap(), vec![0x55_u8; 4096]);
        assert_eq!(std::fs::read(&raw_kernel).unwrap(), vec![0xaa_u8; 512]);

        // A tampered manifest must not verify.
        let tampered = bundle.clone();
        let tampered_manifest = String::from_utf8(manifest_bytes)
            .unwrap()
            .replace("1.3.0", "9.9.9");
        let tamper_dir = directory.path().join("tamper");
        std::fs::create_dir(&tamper_dir).unwrap();
        std::fs::write(tamper_dir.join("rumahl-update.json"), tampered_manifest).unwrap();
        std::fs::write(tamper_dir.join("rumahl-update.sig.json"), &signature).unwrap();
        std::fs::copy(&rootfs_zst, tamper_dir.join("rootfs.ext4.zst")).unwrap();
        std::fs::copy(&kernel_zst, tamper_dir.join("bzImage.zst")).unwrap();
        let tampered_tar = directory.path().join("tamper.tar");
        let status = Command::new("tar")
            .current_dir(&tamper_dir)
            .args([
                "--create",
                "--file",
                tampered_tar.to_str().unwrap(),
                "rumahl-update.json",
                "rumahl-update.sig.json",
                "rootfs.ext4.zst",
                "bzImage.zst",
            ])
            .status()
            .unwrap();
        assert!(status.success());
        let status = Command::new("zstd")
            .args(["-q", "-f", "-o"])
            .arg(&tampered)
            .arg(&tampered_tar)
            .status()
            .unwrap();
        assert!(status.success());
        let extract_two = directory.path().join("extract-two");
        std::fs::create_dir(&extract_two).unwrap();
        assert_eq!(
            updater
                .extract_bundle(&tampered, &extract_two)
                .unwrap_err()
                .code,
            "signature-invalid"
        );
    }
    #[test]
    fn apply_writes_the_inactive_slot_and_arms_grub() {
        if Command::new("zstd").arg("--version").output().is_err()
            || Command::new("mkfs.vfat").arg("--help").output().is_err()
            || Command::new("mmd").arg("--help").output().is_err()
            || Command::new("mcopy").arg("--version").output().is_err()
        {
            return;
        }
        use rumahl_app_packages::{GeneratedKey, KeyStore, trust_store_json};
        let directory = tempfile::tempdir().unwrap();
        let build = directory.path().join("build");
        std::fs::create_dir(&build).unwrap();
        let rootfs_raw = vec![0x55_u8; 4096];
        let kernel_raw = vec![0xaa_u8; 512];
        let rootfs_zst = build.join("rootfs.ext4.zst");
        let kernel_zst = build.join("bzImage.zst");
        let rootfs = build.join("rootfs.raw");
        let kernel = build.join("bzImage.raw");
        std::fs::write(&rootfs, &rootfs_raw).unwrap();
        std::fs::write(&kernel, &kernel_raw).unwrap();
        for (source, target) in [(&rootfs, &rootfs_zst), (&kernel, &kernel_zst)] {
            let output = Command::new("zstd")
                .args(["-q", "-3", "-f", "-o"])
                .arg(target)
                .arg(source)
                .output()
                .unwrap();
            assert!(output.status.success());
        }
        let manifest = UpdateManifest {
            format_version: 1,
            version: "1.3.0".to_owned(),
            channel: "stable".to_owned(),
            architecture: "x86_64".to_owned(),
            schema_version: 2,
            min_schema_version: 2,
            min_installed_version: Some("1.0.0".to_owned()),
            rootfs: UpdatePayload {
                path: "rootfs.ext4.zst".to_owned(),
                size: std::fs::metadata(&rootfs_zst).unwrap().len(),
                raw_size: 4096,
                sha256: sha256_file(&rootfs_zst).unwrap(),
            },
            kernel: UpdatePayload {
                path: "bzImage.zst".to_owned(),
                size: std::fs::metadata(&kernel_zst).unwrap().len(),
                raw_size: 512,
                sha256: sha256_file(&kernel_zst).unwrap(),
            },
        };
        let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
        let generated = GeneratedKey::generate("apply-test-key").unwrap();
        let keystore = KeyStore::new("apply-test-key", *generated.seed()).unwrap();
        let signature = keystore.sign_bytes(&manifest_bytes).unwrap();
        std::fs::write(build.join("rumahl-update.json"), &manifest_bytes).unwrap();
        std::fs::write(build.join("rumahl-update.sig.json"), &signature).unwrap();
        let archive = build.join("bundle.tar");
        let status = Command::new("tar")
            .current_dir(&build)
            .args([
                "--create",
                "--file",
                archive.to_str().unwrap(),
                "rumahl-update.json",
                "rumahl-update.sig.json",
                "rootfs.ext4.zst",
                "bzImage.zst",
            ])
            .status()
            .unwrap();
        assert!(status.success());
        let bundle = build.join("rumahl-update-1.3.0.tar.zst");
        let status = Command::new("zstd")
            .args(["-q", "-f", "-o"])
            .arg(&bundle)
            .arg(&archive)
            .status()
            .unwrap();
        assert!(status.success());
        let trust_store = build.join("trust.json");
        std::fs::write(
            &trust_store,
            trust_store_json("apply-test-key", "com.rumahl", &generated.public_key()).to_string(),
        )
        .unwrap();

        let state_dir = directory.path().join("update-state");
        let platform_state = directory.path().join("platform-state");
        std::fs::create_dir(&platform_state).unwrap();
        rumahl_persistence_sqlite::verify_schema(platform_state.join("platform.sqlite")).unwrap();
        let boot = directory.path().join("boot.vfat");
        File::create(&boot)
            .unwrap()
            .set_len(96 * 1024 * 1024)
            .unwrap();
        let output = Command::new("mkfs.vfat")
            .args(["-F", "32", "-n", "boot"])
            .arg(&boot)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        for path in ["::/EFI", "::/EFI/BOOT"] {
            let output = Command::new("mmd")
                .arg("-i")
                .arg(&boot)
                .arg(path)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let root_a = directory.path().join("root-a");
        let root_b = directory.path().join("root-b");
        for path in [&root_a, &root_b] {
            File::create(path).unwrap().set_len(1024 * 1024).unwrap();
        }
        let os_version = directory.path().join("os-version");
        std::fs::write(&os_version, "1.0.0\n").unwrap();
        let cmdline = directory.path().join("cmdline");
        std::fs::write(&cmdline, "root=/dev/vda2 rumahl.slot=A\n").unwrap();
        let mut updater = SystemUpdater::new(SystemUpdatePaths {
            state_dir: state_dir.clone(),
            platform_state_dir: platform_state,
            boot_device: boot.clone(),
            root_a,
            root_b: root_b.clone(),
            trust_store,
            platform_binary: PathBuf::from("/bin/true"),
            os_version_file: os_version,
            cmdline_file: cmdline,
        });

        let result = updater.apply(&bundle).unwrap();
        assert_eq!(result.get("ok").and_then(Value::as_bool), Some(true));
        assert_eq!(result.get("version").and_then(Value::as_str), Some("1.3.0"));
        assert_eq!(result.get("slot").and_then(Value::as_str), Some("B"));
        let state: SlotState =
            serde_json::from_slice(&std::fs::read(state_dir.join("state.json")).unwrap()).unwrap();
        assert_eq!(state.pending_slot.as_deref(), Some("B"));
        assert_eq!(state.previous_slot.as_deref(), Some("A"));
        assert_eq!(state.update_version.as_deref(), Some("1.3.0"));
        assert_eq!(state.status, "pending");
        let grub = updater.read_grub_env().unwrap();
        assert_eq!(grub.get("pending").map(String::as_str), Some("B"));
        assert_eq!(grub.get("fallback").map(String::as_str), Some("A"));
        assert_eq!(grub.get("tries").map(String::as_str), Some("3"));
        let slot_bytes = std::fs::read(&root_b).unwrap();
        assert_eq!(&slot_bytes[..4096], &rootfs_raw[..]);
        let kernel_check = directory.path().join("kernel-check");
        let output = Command::new("mcopy")
            .args(["-i"])
            .arg(&boot)
            .arg("::/bzImage-b")
            .arg(&kernel_check)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(std::fs::read(&kernel_check).unwrap(), kernel_raw);
    }
}
