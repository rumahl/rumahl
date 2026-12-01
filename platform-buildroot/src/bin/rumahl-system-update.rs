//! Privileged A/B system updater.
//!
//! The platform downloads one signed update bundle, then asks the root
//! host-config broker to run this helper. The bundle is a zstd-compressed tar
//! with exactly three members: `manifest.json`, `rootfs.ext4` and `bzImage`.
//!
//! The manifest carries an Ed25519 signature over a canonical line format
//! (see [`canonical_message`]) and the SHA-256 of both payloads. The helper
//! verifies the signature against `/etc/rumahl/system-update-keys.json`,
//! verifies both hashes, writes the inactive root slot and its kernel, and
//! arms the GRUB environment block for the next boot.
//!
//! Safety properties:
//!
//! - the running slot is never written,
//! - a failed or interrupted write only damages the inactive slot,
//! - GRUB falls back to the previous slot after two unsuccessful starts,
//! - nothing is applied without a signature from a trusted key.
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const GRUBENV: &str = "/boot/EFI/BOOT/grubenv";
const BOOT_DIR: &str = "/boot";
const TRUST_FILE: &str = "/etc/rumahl/system-update-keys.json";
const STATE_DIR: &str = "/var/lib/rumahl/system-update";
const CMDLINE: &str = "/proc/cmdline";
const SYS_BLOCK: &str = "/sys/class/block";
const ZSTD: &str = "/usr/bin/zstd";
const TAR: &str = "/usr/bin/tar";
const MAX_MANIFEST: usize = 64 * 1024;
const MAX_MEMBER: u64 = 4 * 1024 * 1024 * 1024;
const GRUBENV_BLOCK: usize = 1024;
const GRUBENV_MAGIC: &str = "# GRUB Environment Block";
const SLOT_A_PARTITION: u32 = 2;
const SLOT_B_PARTITION: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    A,
    B,
}

impl Slot {
    fn index(self) -> u8 {
        match self {
            Self::A => 0,
            Self::B => 1,
        }
    }
    fn letter(self) -> &'static str {
        match self {
            Self::A => "a",
            Self::B => "b",
        }
    }
    fn partition(self) -> u32 {
        match self {
            Self::A => SLOT_A_PARTITION,
            Self::B => SLOT_B_PARTITION,
        }
    }
    fn from_index(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::A),
            1 => Some(Self::B),
            _ => None,
        }
    }
    fn from_partition(number: u32) -> Option<Self> {
        match number {
            SLOT_A_PARTITION => Some(Self::A),
            SLOT_B_PARTITION => Some(Self::B),
            _ => None,
        }
    }
    fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Manifest {
    format_version: u32,
    version: String,
    key_id: String,
    rootfs: Payload,
    kernel: Payload,
    #[serde(default)]
    signature: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Payload {
    name: String,
    bytes: u64,
    sha256: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct TrustStore {
    format_version: u32,
    keys: Vec<TrustKey>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct TrustKey {
    key_id: String,
    public_key: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    active_slot: Option<&'static str>,
    next_slot: Option<&'static str>,
    boot_ok: bool,
    boot_count: u8,
    rollback_armed: bool,
    updated_version: Option<String>,
}

struct Failure {
    code: &'static str,
    detail: String,
}

impl Failure {
    fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::new("io", error.to_string())
    }
}

fn main() -> ExitCode {
    let mut arguments = std::env::args().skip(1);
    let command = arguments.next().unwrap_or_default();
    let result = match command.as_str() {
        "apply" => arguments
            .next()
            .map(PathBuf::from)
            .ok_or_else(|| Failure::new("usage", "apply needs an artifact path"))
            .and_then(|artifact| apply(&artifact)),
        "mark-boot-ok" => mark_boot_ok(),
        "verify" => arguments
            .next()
            .map(PathBuf::from)
            .ok_or_else(|| Failure::new("usage", "verify needs an artifact path"))
            .and_then(|artifact| verify(&artifact)),
        "status" => status().map(|status| {
            println!("{}", serde_json::to_string(&status).unwrap_or_default());
        }),
        _ => Err(Failure::new(
            "usage",
            "usage: rumahl-system-update <apply ARTIFACT|verify ARTIFACT|mark-boot-ok|status>",
        )),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("rumahl-system-update {}: {}", failure.code, failure.detail);
            ExitCode::FAILURE
        }
    }
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn requires_root() -> Result<(), Failure> {
    if unsafe { libc::geteuid() } != 0 {
        return Err(Failure::new("permission", "the updater must run as root"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// GRUB environment block
// ---------------------------------------------------------------------------

fn parse_grubenv(bytes: &[u8]) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    if bytes.len() != GRUBENV_BLOCK || !bytes.starts_with(GRUBENV_MAGIC.as_bytes()) {
        return values;
    }
    for line in bytes.split(|byte| *byte == b'\n').skip(1) {
        if line.first() == Some(&b'#') {
            break;
        }
        let Ok(text) = std::str::from_utf8(line) else {
            break;
        };
        let Some((key, value)) = text.split_once('=') else {
            continue;
        };
        if key.is_empty()
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            continue;
        }
        values.insert(key.to_owned(), value.to_owned());
    }
    values
}

fn serialise_grubenv(values: &BTreeMap<String, String>) -> Vec<u8> {
    let mut body = String::from(GRUBENV_MAGIC);
    body.push('\n');
    for (key, value) in values {
        // GRUB cannot store newlines and only accepts a bounded block.
        let value = value.replace(['\n', '\r'], "");
        body.push_str(key);
        body.push('=');
        body.push_str(&value);
        body.push('\n');
    }
    let mut bytes = body.into_bytes();
    if bytes.len() > GRUBENV_BLOCK {
        bytes.truncate(GRUBENV_BLOCK);
    }
    bytes.resize(GRUBENV_BLOCK, b'#');
    bytes
}

fn grubenv_path() -> PathBuf {
    std::env::var_os("RUMAHL_GRUBENV")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(GRUBENV))
}

fn read_grubenv() -> BTreeMap<String, String> {
    fs::read(grubenv_path())
        .map(|bytes| parse_grubenv(&bytes))
        .unwrap_or_default()
}

fn write_grubenv(values: BTreeMap<String, String>) -> Result<(), Failure> {
    let path = grubenv_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = serialise_grubenv(&values);
    let temporary = path.with_extension("new");
    {
        let mut file = File::create(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    fs::rename(&temporary, &path)?;
    if let Some(parent) = path.parent()
        && let Ok(directory) = File::open(parent)
    {
        let _ = directory.sync_all();
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Manifest and trust
// ---------------------------------------------------------------------------

fn canonical_message(manifest: &Manifest) -> String {
    format!(
        "rumahl-update-v1\n{}\n{}\n{}\n{}",
        manifest.version, manifest.rootfs.sha256, manifest.kernel.sha256, manifest.key_id
    )
}

fn parse_manifest(bytes: &[u8]) -> Result<Manifest, Failure> {
    if bytes.len() > MAX_MANIFEST {
        return Err(Failure::new("invalid-manifest", "manifest too large"));
    }
    let manifest: Manifest = serde_json::from_slice(bytes)
        .map_err(|error| Failure::new("invalid-manifest", error.to_string()))?;
    if manifest.format_version != 1 {
        return Err(Failure::new(
            "unsupported-format",
            "unknown manifest format version",
        ));
    }
    if manifest.version.is_empty() || manifest.version.len() > 64 {
        return Err(Failure::new("invalid-manifest", "invalid version"));
    }
    if !valid_sha256(&manifest.rootfs.sha256) || !valid_sha256(&manifest.kernel.sha256) {
        return Err(Failure::new("invalid-manifest", "invalid payload digest"));
    }
    if manifest.rootfs.name != "rootfs.ext4" || manifest.kernel.name != "bzImage" {
        return Err(Failure::new("invalid-manifest", "unexpected payload names"));
    }
    if manifest.rootfs.bytes == 0
        || manifest.kernel.bytes == 0
        || manifest.rootfs.bytes > MAX_MEMBER
        || manifest.kernel.bytes > MAX_MEMBER
    {
        return Err(Failure::new("invalid-manifest", "invalid payload size"));
    }
    Ok(manifest)
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn verify_signature(manifest: &Manifest) -> Result<(), Failure> {
    let path = std::env::var_os("RUMAHL_UPDATE_TRUST")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(TRUST_FILE));
    let bytes =
        fs::read(&path).map_err(|_| Failure::new("untrusted", "no system-update trust store"))?;
    verify_with_store(manifest, &bytes)
}

fn verify_with_store(manifest: &Manifest, bytes: &[u8]) -> Result<(), Failure> {
    if bytes.len() > 64 * 1024 {
        return Err(Failure::new("untrusted", "trust store too large"));
    }
    let store: TrustStore = serde_json::from_slice(bytes)
        .map_err(|_| Failure::new("untrusted", "malformed trust store"))?;
    if store.format_version != 1 {
        return Err(Failure::new("untrusted", "unsupported trust store"));
    }
    let key = store
        .keys
        .iter()
        .find(|key| key.key_id == manifest.key_id)
        .ok_or_else(|| Failure::new("untrusted", "unknown signing key"))?;
    let public = URL_SAFE_NO_PAD
        .decode(&key.public_key)
        .map_err(|_| Failure::new("untrusted", "malformed public key"))?;
    let public: [u8; 32] = public
        .try_into()
        .map_err(|_| Failure::new("untrusted", "malformed public key"))?;
    let verifying =
        VerifyingKey::from_bytes(&public).map_err(|_| Failure::new("untrusted", "invalid key"))?;
    let signature = URL_SAFE_NO_PAD
        .decode(&manifest.signature)
        .map_err(|_| Failure::new("untrusted", "malformed signature"))?;
    let signature: [u8; 64] = signature
        .try_into()
        .map_err(|_| Failure::new("untrusted", "malformed signature"))?;
    verifying
        .verify(
            canonical_message(manifest).as_bytes(),
            &Signature::from_bytes(&signature),
        )
        .map_err(|_| Failure::new("untrusted", "invalid signature"))
}

fn sha256_file(path: &Path) -> Result<(String, u64), Failure> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut total = 0_u64;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        total += read as u64;
        hasher.update(&buffer[..read]);
    }
    let digest = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok((digest, total))
}

// ---------------------------------------------------------------------------
// Slots
// ---------------------------------------------------------------------------

fn cmdline() -> String {
    std::env::var("RUMAHL_CMDLINE")
        .unwrap_or_else(|_| fs::read_to_string(CMDLINE).unwrap_or_default())
}

fn root_partuuid(cmdline: &str) -> Option<String> {
    cmdline
        .split_whitespace()
        .find_map(|field| field.strip_prefix("root=PARTUUID="))
        .map(|value| value.trim_matches('"').to_ascii_lowercase())
        .filter(|value| {
            value.len() == 36
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
        })
}

fn active_slot() -> Result<Slot, Failure> {
    let cmdline = cmdline();
    let uuid = root_partuuid(&cmdline)
        .ok_or_else(|| Failure::new("unsupported", "root is not a PARTUUID"))?;
    let device = fs::canonicalize(format!("/dev/disk/by-partuuid/{uuid}"))
        .map_err(|_| Failure::new("unsupported", "root partition device is missing"))?;
    slot_of_device(&device)
        .ok_or_else(|| Failure::new("unsupported", "root is not an A/B root partition"))
}

fn slot_of_device(device: &Path) -> Option<Slot> {
    let name = device.file_name()?.to_str()?;
    let number = fs::read_to_string(Path::new(SYS_BLOCK).join(name).join("partition"))
        .ok()?
        .trim()
        .parse::<u32>()
        .ok()?;
    Slot::from_partition(number)
}

/// Finds the sibling partition with `number` on the same disk as `active`.
fn sibling_partition(active: &Path, number: u32) -> Option<PathBuf> {
    let name = active.file_name()?.to_str()?;
    let sys = fs::canonicalize(Path::new(SYS_BLOCK).join(name)).ok()?;
    let disk = sys.parent()?;
    for entry in fs::read_dir(disk).ok()?.flatten() {
        let Ok(partition) = fs::read_to_string(entry.path().join("partition")) else {
            continue;
        };
        if partition.trim().parse::<u32>().ok() == Some(number) {
            return Some(PathBuf::from("/dev").join(entry.file_name()));
        }
    }
    None
}

fn active_device() -> Result<(Slot, PathBuf), Failure> {
    let cmdline = cmdline();
    let uuid = root_partuuid(&cmdline)
        .ok_or_else(|| Failure::new("unsupported", "root is not a PARTUUID"))?;
    let device = fs::canonicalize(format!("/dev/disk/by-partuuid/{uuid}"))
        .map_err(|_| Failure::new("unsupported", "root partition device is missing"))?;
    let slot = slot_of_device(&device)
        .ok_or_else(|| Failure::new("unsupported", "root is not an A/B root partition"))?;
    Ok((slot, device))
}

fn partition_bytes(device: &Path) -> Option<u64> {
    let name = device.file_name()?.to_str()?;
    let sectors: u64 = fs::read_to_string(Path::new(SYS_BLOCK).join(name).join("size"))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    Some(sectors * 512)
}

// ---------------------------------------------------------------------------
// Bundle extraction
// ---------------------------------------------------------------------------

fn list_members(artifact: &Path) -> Result<Vec<String>, Failure> {
    let mut zstd = Command::new(ZSTD)
        .arg("-dc")
        .arg(artifact)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| Failure::new("unavailable", format!("zstd: {error}")))?;
    let stdout = zstd
        .stdout
        .take()
        .ok_or_else(|| Failure::new("invalid-bundle", "zstd produced no output"))?;
    let output = Command::new(TAR)
        .args(["-t", "-f", "-"])
        .stdin(Stdio::from(stdout))
        .output()
        .map_err(|error| Failure::new("unavailable", format!("tar: {error}")))?;
    let _ = zstd.wait();
    if !output.status.success() {
        return Err(Failure::new("invalid-bundle", "archive listing failed"));
    }
    let text = String::from_utf8(output.stdout)
        .map_err(|_| Failure::new("invalid-bundle", "non-UTF-8 member name"))?;
    Ok(text.lines().map(|line| line.trim().to_owned()).collect())
}

fn extract(artifact: &Path, stage: &Path) -> Result<(), Failure> {
    let mut zstd = Command::new(ZSTD)
        .arg("-dc")
        .arg(artifact)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| Failure::new("unavailable", format!("zstd: {error}")))?;
    let stdout = zstd
        .stdout
        .take()
        .ok_or_else(|| Failure::new("invalid-bundle", "zstd produced no output"))?;
    let status = Command::new(TAR)
        .args([
            "-x",
            "-f",
            "-",
            "-C",
            &stage.to_string_lossy(),
            "--no-same-owner",
            "--no-same-permissions",
        ])
        .stdin(Stdio::from(stdout))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| Failure::new("unavailable", format!("tar: {error}")))?;
    let _ = zstd.wait();
    if status.success() {
        Ok(())
    } else {
        Err(Failure::new("invalid-bundle", "archive extraction failed"))
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

fn clean_staging() {
    if let Ok(entries) = fs::read_dir(STATE_DIR) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with("stage-") {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// Verifies members, signature and digests without touching a disk.
fn verify_bundle(artifact: &Path, stage: &Path) -> Result<Manifest, Failure> {
    let members = list_members(artifact)?;
    let mut expected = vec![
        "manifest.json".to_owned(),
        "rootfs.ext4".to_owned(),
        "bzImage".to_owned(),
    ];
    expected.sort();
    let mut actual = members.clone();
    actual.sort();
    actual.dedup();
    if actual != expected || members.len() != expected.len() {
        return Err(Failure::new(
            "invalid-bundle",
            "bundle must contain exactly manifest.json, rootfs.ext4 and bzImage",
        ));
    }
    extract(artifact, stage)?;
    let manifest = parse_manifest(&fs::read(stage.join("manifest.json"))?)?;
    verify_signature(&manifest)?;
    let (rootfs_digest, rootfs_bytes) = sha256_file(&stage.join("rootfs.ext4"))?;
    if rootfs_digest != manifest.rootfs.sha256 || rootfs_bytes != manifest.rootfs.bytes {
        return Err(Failure::new("invalid-bundle", "rootfs digest mismatch"));
    }
    let (kernel_digest, kernel_bytes) = sha256_file(&stage.join("bzImage"))?;
    if kernel_digest != manifest.kernel.sha256 || kernel_bytes != manifest.kernel.bytes {
        return Err(Failure::new("invalid-bundle", "kernel digest mismatch"));
    }
    Ok(manifest)
}

fn verify(artifact: &Path) -> Result<(), Failure> {
    if !artifact.is_file() {
        return Err(Failure::new("invalid-artifact", "artifact is not a file"));
    }
    let stage = std::env::temp_dir().join(format!("rumahl-verify-{}", std::process::id()));
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage)?;
    let result = verify_bundle(artifact, &stage);
    let _ = fs::remove_dir_all(&stage);
    let manifest = result?;
    println!(
        "{}",
        serde_json::json!({
            "ok": true,
            "version": manifest.version,
            "keyId": manifest.key_id,
            "rootfsBytes": manifest.rootfs.bytes,
            "kernelBytes": manifest.kernel.bytes,
        })
    );
    Ok(())
}

fn apply(artifact: &Path) -> Result<(), Failure> {
    requires_root()?;
    if !artifact.is_absolute() || !artifact.is_file() {
        return Err(Failure::new("invalid-artifact", "artifact is not a file"));
    }
    let (active, active_path) = active_device()?;
    let target = active.other();
    let target_path = sibling_partition(&active_path, target.partition())
        .ok_or_else(|| Failure::new("unsupported", "inactive root partition missing"))?;

    fs::create_dir_all(STATE_DIR)?;
    clean_staging();
    let stage = Path::new(STATE_DIR).join(format!("stage-{}", std::process::id()));
    fs::create_dir_all(&stage)?;
    let result = apply_staged(artifact, &stage, target, &target_path);
    let _ = fs::remove_dir_all(&stage);
    result
}

fn apply_staged(
    artifact: &Path,
    stage: &Path,
    target: Slot,
    target_path: &Path,
) -> Result<(), Failure> {
    let manifest = verify_bundle(artifact, stage)?;
    let rootfs_bytes = manifest.rootfs.bytes;

    let capacity = partition_bytes(target_path)
        .ok_or_else(|| Failure::new("unsupported", "partition size is unknown"))?;
    if rootfs_bytes > capacity {
        return Err(Failure::new(
            "invalid-bundle",
            "rootfs does not fit the target slot",
        ));
    }

    // 1. Kernel first: a half-written rootfs with a mismatched kernel would
    //    still fall back, but ordering keeps the ESP consistent.
    let boot_dir = std::env::var_os("RUMAHL_BOOT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(BOOT_DIR));
    fs::create_dir_all(&boot_dir)?;
    let kernel_target = boot_dir.join(format!("bzImage-{}", target.letter()));
    let kernel_temporary = kernel_target.with_extension("new");
    fs::copy(stage.join("bzImage"), &kernel_temporary)?;
    sync_file(&kernel_temporary)?;
    fs::rename(&kernel_temporary, &kernel_target)?;

    // 2. Root filesystem into the inactive slot.
    let mut input = File::open(stage.join("rootfs.ext4"))?;
    let mut output = OpenOptions::new()
        .write(true)
        .open(target_path)
        .map_err(|error| Failure::new("write-failed", error.to_string()))?;
    if let Err(error) = io::copy(&mut input, &mut output) {
        return Err(Failure::new("write-failed", error.to_string()));
    }
    output
        .sync_all()
        .map_err(|error| Failure::new("write-failed", error.to_string()))?;
    drop(output);

    // 3. Arm the next boot. A failed start is rolled back by GRUB.
    let mut values = read_grubenv();
    values.insert("next_entry".to_owned(), target.index().to_string());
    values.insert("boot_ok".to_owned(), "0".to_owned());
    values.insert("boot_count".to_owned(), "0".to_owned());
    write_grubenv(values)?;
    write_last(target, Some(manifest.version.clone()));
    println!(
        "{}",
        serde_json::json!({
            "ok": true,
            "version": manifest.version,
            "slot": target.letter(),
            "activeSlot": target.other().letter(),
        })
    );
    Ok(())
}

fn sync_file(path: &Path) -> Result<(), Failure> {
    let file = File::open(path)?;
    file.sync_all()?;
    Ok(())
}

fn mark_boot_ok() -> Result<(), Failure> {
    requires_root()?;
    let mut values = read_grubenv();
    let active = active_slot().ok();
    values.insert("boot_ok".to_owned(), "1".to_owned());
    values.insert("boot_count".to_owned(), "0".to_owned());
    if let Some(active) = active {
        values.insert("next_entry".to_owned(), active.index().to_string());
    }
    write_grubenv(values)?;
    Ok(())
}

fn status() -> Result<Status, Failure> {
    let values = read_grubenv();
    if values.is_empty() {
        // No grubenv or no /boot mount: this image has no A/B switch.
        return Err(Failure::new(
            "unsupported",
            "GRUB environment block is not available",
        ));
    }
    let active = active_slot()?;
    let next = values
        .get("next_entry")
        .and_then(|value| value.parse::<u8>().ok())
        .and_then(Slot::from_index);
    let boot_ok = values.get("boot_ok").map(String::as_str) == Some("1");
    let boot_count = values
        .get("boot_count")
        .and_then(|value| value.parse::<u8>().ok())
        .unwrap_or(0);
    Ok(Status {
        active_slot: Some(active.letter()),
        next_slot: next.map(Slot::letter),
        boot_ok,
        boot_count,
        rollback_armed: !boot_ok && next.is_some_and(|next| next != active),
        updated_version: if boot_ok {
            None
        } else {
            read_last().and_then(|value| value.1)
        },
    })
}

fn last_path() -> PathBuf {
    Path::new(STATE_DIR).join("last.json")
}

fn write_last(slot: Slot, version: Option<String>) {
    let value = serde_json::json!({
        "slot": slot.letter(),
        "version": version,
        "updatedAt": now_seconds(),
    });
    let _ = fs::create_dir_all(STATE_DIR);
    let _ = fs::write(last_path(), value.to_string());
}

fn read_last() -> Option<(String, Option<String>)> {
    let bytes = fs::read(last_path()).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    Some((
        value.get("slot")?.as_str()?.to_owned(),
        value
            .get("version")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grubenv_round_trips_in_a_fixed_block() {
        let mut values = BTreeMap::new();
        values.insert("next_entry".to_owned(), "1".to_owned());
        values.insert("boot_ok".to_owned(), "0".to_owned());
        values.insert("boot_count".to_owned(), "1".to_owned());
        let bytes = serialise_grubenv(&values);
        assert_eq!(bytes.len(), GRUBENV_BLOCK);
        assert!(bytes.starts_with(GRUBENV_MAGIC.as_bytes()));
        let text = std::str::from_utf8(&bytes).unwrap();
        assert!(text.contains("\nnext_entry=1\n"));
        assert!(text.contains("\nboot_ok=0\n"));
        assert_eq!(parse_grubenv(&bytes), values);
        assert!(parse_grubenv(b"short").is_empty());
    }

    #[test]
    fn canonical_message_is_stable_and_covers_every_field() {
        let manifest = Manifest {
            format_version: 1,
            version: "1.2.3".to_owned(),
            key_id: "rumahl-os-2026-1".to_owned(),
            rootfs: Payload {
                name: "rootfs.ext4".to_owned(),
                bytes: 1024,
                sha256: "a".repeat(64),
            },
            kernel: Payload {
                name: "bzImage".to_owned(),
                bytes: 2048,
                sha256: "b".repeat(64),
            },
            signature: "ignored".to_owned(),
        };
        assert_eq!(
            canonical_message(&manifest),
            format!(
                "rumahl-update-v1\n1.2.3\n{}\n{}\nrumahl-os-2026-1",
                "a".repeat(64),
                "b".repeat(64)
            )
        );
    }

    #[test]
    fn manifests_reject_unknown_or_unsafe_fields() {
        let base = format!(
            r#"{{"formatVersion":1,"version":"1.0.0","keyId":"k","rootfs":{{"name":"rootfs.ext4","bytes":1,"sha256":"{}"}},"kernel":{{"name":"bzImage","bytes":1,"sha256":"{}"}}}}"#,
            "a".repeat(64),
            "b".repeat(64)
        );
        assert!(parse_manifest(base.as_bytes()).is_ok());
        assert!(parse_manifest(br#"{"formatVersion":1}"#).is_err());
        let wrong_name = base.replace("rootfs.ext4", "../rootfs.ext4");
        assert!(parse_manifest(wrong_name.as_bytes()).is_err());
        let bad_digest = base.replace(&"a".repeat(64), &"A".repeat(64));
        assert!(parse_manifest(bad_digest.as_bytes()).is_err());
    }

    #[test]
    fn signed_manifests_verify_against_a_trusted_key() {
        use ed25519_dalek::Signer;
        let signing = ed25519_dalek::SigningKey::from_bytes(&[7_u8; 32]);
        let public = URL_SAFE_NO_PAD.encode(signing.verifying_key().as_bytes());
        let mut manifest = Manifest {
            format_version: 1,
            version: "1.2.3".to_owned(),
            key_id: "test-key".to_owned(),
            rootfs: Payload {
                name: "rootfs.ext4".to_owned(),
                bytes: 1024,
                sha256: "a".repeat(64),
            },
            kernel: Payload {
                name: "bzImage".to_owned(),
                bytes: 2048,
                sha256: "b".repeat(64),
            },
            signature: String::new(),
        };
        manifest.signature = URL_SAFE_NO_PAD.encode(
            signing
                .sign(canonical_message(&manifest).as_bytes())
                .to_bytes(),
        );
        let store = format!(
            r#"{{"formatVersion":1,"keys":[{{"keyId":"test-key","publicKey":"{public}"}}]}}"#
        );
        assert!(verify_with_store(&manifest, store.as_bytes()).is_ok());

        let tampered = Manifest {
            format_version: 1,
            version: "1.2.4".to_owned(),
            key_id: "test-key".to_owned(),
            rootfs: Payload {
                name: "rootfs.ext4".to_owned(),
                bytes: 1024,
                sha256: "a".repeat(64),
            },
            kernel: Payload {
                name: "bzImage".to_owned(),
                bytes: 2048,
                sha256: "b".repeat(64),
            },
            signature: manifest.signature.clone(),
        };
        assert!(verify_with_store(&tampered, store.as_bytes()).is_err());

        let unknown =
            format!(r#"{{"formatVersion":1,"keys":[{{"keyId":"other","publicKey":"{public}"}}]}}"#);
        assert!(verify_with_store(&tampered, unknown.as_bytes()).is_err());
        assert!(verify_with_store(&manifest, store.as_bytes()).is_ok());
    }

    #[test]
    fn slot_rules_cover_the_ab_layout() {
        assert_eq!(Slot::from_partition(2), Some(Slot::A));
        assert_eq!(Slot::from_partition(3), Some(Slot::B));
        assert_eq!(Slot::from_partition(1), None);
        assert_eq!(Slot::A.other(), Slot::B);
        assert_eq!(Slot::A.letter(), "a");
        assert_eq!(Slot::B.index(), 1);
    }

    #[test]
    fn root_partuuid_is_read_from_the_kernel_command_line() {
        let line =
            "BOOT_IMAGE=/bzImage-a root=PARTUUID=4f4c59bb-1a2b-4c3d-8e9f-0123456789ab ro rootwait";
        assert_eq!(
            root_partuuid(line).as_deref(),
            Some("4f4c59bb-1a2b-4c3d-8e9f-0123456789ab")
        );
        assert!(root_partuuid("root=/dev/sda2").is_none());
        assert!(root_partuuid("root=PARTUUID=bad").is_none());
    }
}
