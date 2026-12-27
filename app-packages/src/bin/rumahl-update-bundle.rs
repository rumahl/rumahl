//! Builds and signs a rumahl OS A/B update bundle (`.tar.zst`).
//!
//! Layout inside the archive:
//!   rumahl-update.json      signed manifest (version, schema, payload hashes)
//!   rumahl-update.sig.json  detached Ed25519 signature over manifest bytes
//!   rootfs.ext4.zst         compressed root slot filesystem image
//!   bzImage.zst             compressed kernel image
use std::collections::HashMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use rumahl_app_packages::{KeyStore, trust_store_json};
use serde_json::json;
use sha2::{Digest, Sha256};

const HELP: &str = "\
Usage:
  rumahl-update-bundle --version VERSION --rootfs FILE --kernel FILE \\
    --keystore FILE --output FILE --schema-version N --min-schema-version N \\
    [--min-installed-version V] [--channel stable|beta]
  rumahl-update-bundle --write-trust-store FILE --keystore FILE
";

fn main() -> ExitCode {
    if std::env::args().any(|argument| argument == "--help" || argument == "-h") {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let result = parse_options().and_then(run);
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rumahl-update-bundle: {error}");
            ExitCode::FAILURE
        }
    }
}

fn parse_options() -> Result<HashMap<String, String>, Box<dyn Error>> {
    let mut options = HashMap::new();
    let mut arguments = std::env::args().skip(1);
    while let Some(option) = arguments.next() {
        let value = arguments.next().ok_or("missing option value")?;
        if !option.starts_with("--") {
            return Err(format!("unexpected argument {option}").into());
        }
        options.insert(option, value);
    }
    Ok(options)
}

fn required<'a>(
    options: &'a HashMap<String, String>,
    key: &str,
) -> Result<&'a str, Box<dyn Error>> {
    options
        .get(key)
        .map(String::as_str)
        .ok_or_else(|| format!("missing {key}").into())
}

fn valid_version(value: &str) -> bool {
    let clean = value.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next().unwrap_or("");
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

fn sha256_file(path: &Path) -> Result<[u8; 32], Box<dyn Error>> {
    use std::io::Read;
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().into())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn run(mut options: HashMap<String, String>) -> Result<(), Box<dyn Error>> {
    if let Some(output) = options.remove("--write-trust-store") {
        let keystore_path = PathBuf::from(required(&options, "--keystore")?);
        if !keystore_path.is_file() {
            return Err(format!("missing input {}", keystore_path.display()).into());
        }
        let keystore = KeyStore::parse(&fs::read(&keystore_path)?)?;
        let signer = keystore.signer()?;
        let trust = trust_store_json(keystore.key_id(), "com.rumahl", &signer.public_key());
        let mut bytes = serde_json::to_vec_pretty(&trust)?;
        bytes.push(b'\n');
        fs::write(&output, bytes)?;
        println!(
            "Wrote update trust store {} for key {}",
            output,
            keystore.key_id()
        );
        return Ok(());
    }
    let version = required(&options, "--version")?
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_owned();
    if !valid_version(&version) {
        return Err("version must use major.minor.patch".into());
    }
    let rootfs = PathBuf::from(required(&options, "--rootfs")?);
    let kernel = PathBuf::from(required(&options, "--kernel")?);
    let keystore_path = PathBuf::from(required(&options, "--keystore")?);
    let output = PathBuf::from(required(&options, "--output")?);
    let schema_version: u64 = required(&options, "--schema-version")?.parse()?;
    let min_schema_version: u64 = required(&options, "--min-schema-version")?.parse()?;
    if schema_version == 0 || min_schema_version == 0 || min_schema_version > schema_version {
        return Err("invalid schema range".into());
    }
    let min_installed_version = options
        .remove("--min-installed-version")
        .unwrap_or_else(|| "0.1.0".to_owned());
    if !valid_version(&min_installed_version) {
        return Err("min-installed-version must use major.minor.patch".into());
    }
    let channel = options
        .remove("--channel")
        .unwrap_or_else(|| "stable".to_owned());
    if channel != "stable" && channel != "beta" {
        return Err("channel must be stable or beta".into());
    }
    for file in [&rootfs, &kernel, &keystore_path] {
        if !file.is_file() {
            return Err(format!("missing input {}", file.display()).into());
        }
    }
    if output.exists() {
        return Err(format!("output already exists: {}", output.display()).into());
    }
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let work = parent.join(format!(".rumahl-update-bundle-{}", std::process::id()));
    if work.exists() {
        fs::remove_dir_all(&work)?;
    }
    fs::create_dir(&work)?;
    let result = (|| -> Result<(), Box<dyn Error>> {
        let rootfs_raw = fs::metadata(&rootfs)?.len();
        let kernel_raw = fs::metadata(&kernel)?.len();
        let rootfs_zst = work.join("rootfs.ext4.zst");
        let kernel_zst = work.join("bzImage.zst");
        compress(&rootfs, &rootfs_zst)?;
        compress(&kernel, &kernel_zst)?;

        let manifest = json!({
            "formatVersion": 1,
            "version": version,
            "channel": channel,
            "architecture": "x86_64",
            "schemaVersion": schema_version,
            "minSchemaVersion": min_schema_version,
            "minInstalledVersion": min_installed_version,
            "rootfs": {
                "path": "rootfs.ext4.zst",
                "size": fs::metadata(&rootfs_zst)?.len(),
                "rawSize": rootfs_raw,
                "sha256": hex(&sha256_file(&rootfs_zst)?),
            },
            "kernel": {
                "path": "bzImage.zst",
                "size": fs::metadata(&kernel_zst)?.len(),
                "rawSize": kernel_raw,
                "sha256": hex(&sha256_file(&kernel_zst)?),
            },
        });
        let manifest_bytes = serde_json::to_vec(&manifest)?;
        let keystore = KeyStore::parse(&fs::read(&keystore_path)?)?;
        let signature = keystore.sign_bytes(&manifest_bytes)?;
        fs::write(work.join("rumahl-update.json"), &manifest_bytes)?;
        fs::write(work.join("rumahl-update.sig.json"), &signature)?;

        let tar_path = work.join("bundle.tar");
        let status = Command::new("tar")
            .current_dir(&work)
            .args([
                "--create",
                "--file",
                tar_path.to_str().ok_or("non-UTF-8 path")?,
                "--sort=name",
                "--mtime=@0",
                "--owner=0",
                "--group=0",
                "--numeric-owner",
                "rumahl-update.json",
                "rumahl-update.sig.json",
                "rootfs.ext4.zst",
                "bzImage.zst",
            ])
            .status()?;
        if !status.success() {
            return Err("tar failed".into());
        }
        let temporary = parent.join(format!(
            ".rumahl-update-output-{}.tar.zst",
            std::process::id()
        ));
        let _ = fs::remove_file(&temporary);
        let status = Command::new("zstd")
            .args(["-q", "-T0", "-3", "-o"])
            .arg(&temporary)
            .arg(&tar_path)
            .status()?;
        if !status.success() {
            let _ = fs::remove_file(&temporary);
            return Err("zstd failed".into());
        }
        let size = fs::metadata(&temporary)?.len();
        if size == 0 || size > 4 * 1024 * 1024 * 1024 {
            let _ = fs::remove_file(&temporary);
            return Err("bundle size is outside the supported range".into());
        }
        fs::rename(&temporary, &output)?;
        println!(
            "Wrote signed update bundle {} (version {}, schema {}, {} bytes)",
            output.display(),
            version,
            schema_version,
            size
        );
        Ok(())
    })();
    let _ = fs::remove_dir_all(&work);
    result
}

fn compress(source: &Path, destination: &Path) -> Result<(), Box<dyn Error>> {
    let status = Command::new("zstd")
        .args(["-q", "-T0", "-3", "-f", "-o"])
        .arg(destination)
        .arg(source)
        .status()?;
    if !status.success() {
        return Err("zstd failed".into());
    }
    Ok(())
}
