use std::collections::HashMap;
use std::error::Error;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use rumahl_app_packages::{
    GeneratedKey, KeyStore, PackageManifest, PackageVerifier, PublisherRegistration, TrustStore,
    current_unix_seconds, trust_store_json, write_key_store,
};
use serde_json::{Value, json};

const HELP: &str = "\
Usage:
  rumahl-package --version
  rumahl-package keygen --key-id ID --publisher PUBLISHER --keystore FILE [--trust-store FILE]
  rumahl-package register --keystore FILE --publisher PUBLISHER --github ACCOUNT [--github-org ORG] --out FILE
  rumahl-package verify-registration --file FILE
  rumahl-package sign --package DIR --manifest TEMPLATE.json --keystore FILE
  rumahl-package verify --package DIR --trust-store FILE
  rumahl-package update

The CLI checks GitHub for a newer release before running a command and prints a
notice when one is available. Run `rumahl-package update` to download, verify
and install the latest Linux binary in place.

Environment:
  RUMAHL_PACKAGE_DISABLE_UPDATE_CHECK=1  skip the automatic update check
  RUMAHL_PACKAGE_AUTO_UPDATE=1           install a newer release automatically
  RUMAHL_PACKAGE_RELEASE_API=URL         override the GitHub latest-release API
";

const DEFAULT_RELEASE_API: &str =
    "https://api.github.com/repos/rumahl/rumahl-package/releases/latest";
const UPDATE_CHECK_TTL_SECONDS: u64 = 6 * 60 * 60;
const UPDATE_FAILURE_TTL_SECONDS: u64 = 60 * 60;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments
        .iter()
        .any(|argument| argument == "--help" || argument == "-h")
    {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let wants_version = arguments
        .iter()
        .any(|argument| argument == "--version" || argument == "-V");
    let command = arguments.first().map(String::as_str);
    let skip_check = matches!(command, Some("update" | "self-update"))
        || env_flag("RUMAHL_PACKAGE_DISABLE_UPDATE_CHECK");
    let auto_update = env_flag("RUMAHL_PACKAGE_AUTO_UPDATE") && !wants_version;
    if !skip_check {
        maybe_update_before_command(auto_update);
    }
    if wants_version {
        println!("rumahl-package {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    match run(arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rumahl-package: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: Vec<String>) -> Result<(), Box<dyn Error>> {
    let mut arguments = arguments.into_iter();
    let command = arguments.next().ok_or("missing command")?;
    let options = parse_options(arguments)?;

    match command.as_str() {
        "keygen" => keygen(&options),
        "register" => register(&options),
        "verify-registration" => verify_registration(&options),
        "sign" => sign(&options),
        "verify" => verify(&options),
        "update" | "self-update" => update_command(),
        "version" => {
            println!("rumahl-package {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        other => Err(format!("unknown command '{other}'").into()),
    }
}

fn keygen(options: &HashMap<String, String>) -> Result<(), Box<dyn Error>> {
    let key_id = required(options, "--key-id")?;
    let publisher = required(options, "--publisher")?;
    let keystore_path = PathBuf::from(required(options, "--keystore")?);

    let generated = GeneratedKey::generate(key_id)?;
    write_key_store(&keystore_path, &generated.key_store())?;

    let entry = trust_store_json(key_id, publisher, &generated.public_key());
    println!("Wrote signing key {key_id} to {}.", keystore_path.display());

    if let Some(path) = options.get("--trust-store") {
        let path = Path::new(path);
        merge_trust_store(path, entry["keys"][0].clone())?;
        println!("Added {key_id} to {}.", path.display());
    } else {
        let document = json!({ "formatVersion": 1, "keys": [entry["keys"][0].clone()] });
        println!(
            "Trust store entry:\n{}",
            serde_json::to_string_pretty(&document)?
        );
    }
    Ok(())
}

fn register(options: &HashMap<String, String>) -> Result<(), Box<dyn Error>> {
    let keystore_path = PathBuf::from(required(options, "--keystore")?);
    let publisher = required(options, "--publisher")?;
    let github = required(options, "--github")?;
    let github_org = options.get("--github-org").map(String::as_str);
    let out_path = PathBuf::from(required(options, "--out")?);

    let keystore_bytes = fs::read(&keystore_path)?;
    let keystore = KeyStore::parse(&keystore_bytes)?;
    let signer = keystore.signer()?;
    let created_at = current_unix_seconds()?;
    let registration =
        PublisherRegistration::create(&signer, publisher, github, github_org, created_at)?;
    let bytes = registration.to_json_bytes()?;
    fs::write(&out_path, &bytes)?;

    println!(
        "Wrote signed publisher registration for {} with key {} to {}.",
        registration.publisher_id(),
        registration.key_id(),
        out_path.display()
    );
    println!();
    println!("Public key: {}", registration.public_key_encoded());
    println!();
    println!(
        "Next: add this file as publishers/{}/{}.json in a pull request to rumahl/apps.",
        registration.publisher_id(),
        registration.key_id()
    );
    println!("A maintainer verifies the proof and GitHub identity, then adds the public key");
    println!("to the root-signed store trust document. Never share the private keystore.");
    Ok(())
}

fn verify_registration(options: &HashMap<String, String>) -> Result<(), Box<dyn Error>> {
    let file = PathBuf::from(required(options, "--file")?);
    let bytes = fs::read(&file)?;
    let registration = PublisherRegistration::verify(&bytes)?;
    println!(
        "Verified publisher registration for {}.",
        registration.publisher_id()
    );
    println!("Key id: {}", registration.key_id());
    println!("Public key: {}", registration.public_key_encoded());
    println!("Created at: {}", registration.created_at());
    println!();
    println!("Trust-store entry:");
    println!(
        "{}",
        serde_json::to_string_pretty(&registration.trust_entry())?
    );
    Ok(())
}

fn sign(options: &HashMap<String, String>) -> Result<(), Box<dyn Error>> {
    let package_dir = PathBuf::from(required(options, "--package")?);
    let manifest_path = required(options, "--manifest")?;
    let keystore_path = required(options, "--keystore")?;

    let template_bytes = fs::read(manifest_path)?;
    let template = PackageManifest::from_bytes(&template_bytes)?;

    let keystore_bytes = fs::read(keystore_path)?;
    let keystore = KeyStore::parse(&keystore_bytes)?;
    let signer = keystore.signer()?;

    signer.sign(&package_dir, &template)?;
    println!(
        "Signed {} with key {}.",
        package_dir.display(),
        signer.key_id()
    );
    Ok(())
}

fn verify(options: &HashMap<String, String>) -> Result<(), Box<dyn Error>> {
    let package_dir = PathBuf::from(required(options, "--package")?);
    let trust_store_path = required(options, "--trust-store")?;

    let trust_store_bytes = fs::read(trust_store_path)?;
    let trust_store = TrustStore::from_bytes(&trust_store_bytes)?;
    let verified = PackageVerifier::new(trust_store).verify(&package_dir)?;

    println!(
        "Verified {} file(s) from publisher {} with key {}.",
        verified.files().len(),
        verified.publisher_id().as_str(),
        verified.signing_key_id()
    );
    Ok(())
}

fn merge_trust_store(path: &Path, entry: Value) -> Result<(), Box<dyn Error>> {
    let mut document: Value = if path.exists() {
        let bytes = fs::read(path)?;
        TrustStore::from_bytes(&bytes)?;
        serde_json::from_slice(&bytes)?
    } else {
        json!({ "formatVersion": 1, "keys": [] })
    };

    let keys = document
        .get_mut("keys")
        .and_then(Value::as_array_mut)
        .ok_or("trust store document has no keys array")?;
    if keys
        .iter()
        .any(|existing| existing.get("keyId") == entry.get("keyId"))
    {
        return Err(format!(
            "key id {} is already present",
            entry.get("keyId").and_then(Value::as_str).unwrap_or("")
        )
        .into());
    }
    keys.push(entry);

    fs::write(path, serde_json::to_vec_pretty(&document)?)?;
    Ok(())
}

fn required<'a>(
    options: &'a HashMap<String, String>,
    name: &str,
) -> Result<&'a str, Box<dyn Error>> {
    options
        .get(name)
        .map(String::as_str)
        .ok_or_else(|| format!("missing required option {name}").into())
}

fn env_flag(name: &str) -> bool {
    matches!(
        std::env::var(name).as_deref(),
        Ok("1" | "true" | "TRUE" | "yes" | "YES")
    )
}

fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Release {
    version: String,
    tag: String,
    url: String,
    assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ReleaseAsset {
    name: String,
    url: String,
}

fn parse_release(body: &str) -> Result<Release, Box<dyn Error>> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|error| format!("GitHub returned an invalid release response: {error}"))?;
    let tag = value
        .get("tag_name")
        .and_then(serde_json::Value::as_str)
        .ok_or("GitHub release response has no tag_name")?
        .to_owned();
    let version = tag
        .strip_prefix("rumahl-package-v")
        .or_else(|| tag.strip_prefix('v'))
        .unwrap_or(&tag)
        .to_owned();
    let url = value
        .get("html_url")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("https://github.com/rumahl/rumahl-package/releases/latest")
        .to_owned();
    let assets = value
        .get("assets")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|asset| {
                    let name = asset.get("name")?.as_str()?.to_owned();
                    let url = asset.get("browser_download_url")?.as_str()?.to_owned();
                    Some(ReleaseAsset { name, url })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Release {
        version,
        tag,
        url,
        assets,
    })
}

fn parse_version(raw: &str) -> Option<(u64, u64, u64)> {
    let core = raw.split(['-', '+']).next()?.trim_start_matches('v');
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(candidate), Some(current)) => candidate > current,
        _ => false,
    }
}

fn release_client() -> Result<reqwest::blocking::Client, reqwest::Error> {
    reqwest::blocking::Client::builder()
        .user_agent(format!("rumahl-package/{}", current_version()))
        .connect_timeout(Duration::from_millis(900))
        .timeout(Duration::from_millis(2200))
        .build()
}

fn release_api() -> String {
    std::env::var("RUMAHL_PACKAGE_RELEASE_API")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_RELEASE_API.to_owned())
}

fn fetch_latest_release() -> Result<Release, Box<dyn Error>> {
    let body = release_client()?
        .get(release_api())
        .header("accept", "application/vnd.github+json")
        .send()?
        .error_for_status()?
        .text()?;
    parse_release(&body)
}

fn now_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn update_cache_path() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("RUMAHL_PACKAGE_CACHE_FILE") {
        if !path.trim().is_empty() {
            return Some(PathBuf::from(path));
        }
    }
    if let Ok(cache) = std::env::var("XDG_CACHE_HOME") {
        if !cache.trim().is_empty() {
            return Some(PathBuf::from(cache).join("rumahl-package/update-check.json"));
        }
    }
    std::env::var("HOME")
        .ok()
        .filter(|home| !home.trim().is_empty())
        .map(|home| PathBuf::from(home).join(".cache/rumahl-package/update-check.json"))
}

struct CachedUpdate {
    version: String,
    url: String,
}

fn read_update_cache(path: &Path) -> Option<CachedUpdate> {
    let bytes = fs::read(path).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let checked_at = value.get("checkedAt")?.as_u64()?;
    let age = now_unix_seconds().saturating_sub(checked_at);
    let failed = value
        .get("failed")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let ttl = if failed {
        UPDATE_FAILURE_TTL_SECONDS
    } else {
        UPDATE_CHECK_TTL_SECONDS
    };
    if age >= ttl {
        return None;
    }
    if failed {
        return Some(CachedUpdate {
            version: String::new(),
            url: String::new(),
        });
    }
    Some(CachedUpdate {
        version: value.get("version")?.as_str()?.to_owned(),
        url: value
            .get("url")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("https://github.com/rumahl/rumahl-package/releases/latest")
            .to_owned(),
    })
}

fn write_update_cache(path: &Path, update: Option<&CachedUpdate>) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let payload = match update {
        Some(update) => serde_json::json!({
            "checkedAt": now_unix_seconds(),
            "failed": false,
            "version": update.version,
            "url": update.url,
        }),
        None => serde_json::json!({
            "checkedAt": now_unix_seconds(),
            "failed": true,
        }),
    };
    if let Ok(bytes) = serde_json::to_vec(&payload) {
        let _ = fs::write(path, bytes);
    }
}

fn refresh_update_cache() -> Option<CachedUpdate> {
    let path = update_cache_path();
    if let Some(path) = path.as_deref() {
        if let Some(cached) = read_update_cache(path) {
            return if cached.version.is_empty() {
                None
            } else {
                Some(cached)
            };
        }
    }
    let latest = match fetch_latest_release() {
        Ok(release) => Some(CachedUpdate {
            version: release.version,
            url: release.url,
        }),
        Err(_) => None,
    };
    if let Some(path) = path.as_deref() {
        write_update_cache(path, latest.as_ref());
    }
    latest
}

fn maybe_update_before_command(auto_update: bool) {
    let Some(update) = refresh_update_cache() else {
        return;
    };
    if !is_newer(&update.version, current_version()) {
        return;
    }
    if auto_update {
        match perform_self_update() {
            Ok(message) => eprintln!("rumahl-package: {message}"),
            Err(error) => {
                eprintln!(
                    "rumahl-package: a newer release v{} is available (current v{}). Run `rumahl-package update` to install it ({error}).",
                    update.version,
                    current_version()
                );
            }
        }
        return;
    }
    eprintln!(
        "rumahl-package: a newer release v{} is available (current v{}). Run `rumahl-package update` or download it from {}.",
        update.version,
        current_version(),
        update.url
    );
}

fn update_command() -> Result<(), Box<dyn Error>> {
    let message = perform_self_update()?;
    println!("{message}");
    Ok(())
}

fn build_asset_name() -> Result<&'static str, Box<dyn Error>> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Ok("rumahl-package-linux-x86_64"),
        ("linux", "aarch64") => Ok("rumahl-package-linux-aarch64"),
        (os, arch) => Err(format!(
            "this release only ships Linux x86_64 and aarch64 binaries (running on {os}/{arch})"
        )
        .into()),
    }
}

fn find_asset<'a>(release: &'a Release, name: &str) -> Result<&'a ReleaseAsset, Box<dyn Error>> {
    release
        .assets
        .iter()
        .find(|asset| asset.name == name)
        .ok_or_else(|| format!("release {} has no asset named {name}", release.tag).into())
}

fn download_bytes(
    client: &reqwest::blocking::Client,
    url: &str,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let response = client.get(url).send()?.error_for_status()?;
    Ok(response.bytes()?.to_vec())
}

fn expected_sha256(checksums: &str, asset_name: &str) -> Option<String> {
    checksums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let digest = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        if name == asset_name
            && digest.len() == 64
            && digest
                .chars()
                .all(|character| character.is_ascii_hexdigit())
        {
            Some(digest.to_ascii_lowercase())
        } else {
            None
        }
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut output, "{byte:02x}");
    }
    output
}

fn perform_self_update() -> Result<String, Box<dyn Error>> {
    let latest = fetch_latest_release()?;
    if !is_newer(&latest.version, current_version()) {
        return Ok(format!(
            "rumahl-package {} is already up to date.",
            current_version()
        ));
    }
    let asset_name = build_asset_name()?;
    let binary_asset = find_asset(&latest, asset_name)?;
    let checksums_asset = find_asset(&latest, "SHA256SUMS")?;
    let client = reqwest::blocking::Client::builder()
        .user_agent(format!("rumahl-package/{}", current_version()))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .build()?;
    let checksums = String::from_utf8(download_bytes(&client, &checksums_asset.url)?)
        .map_err(|_| "SHA256SUMS is not valid UTF-8")?;
    let expected = expected_sha256(&checksums, asset_name)
        .ok_or_else(|| format!("SHA256SUMS has no entry for {asset_name}"))?;
    let binary = download_bytes(&client, &binary_asset.url)?;
    let actual = sha256_hex(&binary);
    if actual != expected {
        return Err(format!(
            "checksum mismatch for {asset_name}: expected {expected}, got {actual}"
        )
        .into());
    }
    let current_executable = std::env::current_exe()?;
    let executable = current_executable
        .canonicalize()
        .unwrap_or(current_executable);
    let parent = executable
        .parent()
        .ok_or("could not determine the directory of the running executable")?;
    let temporary = parent.join(format!(".rumahl-package-update-{}.tmp", std::process::id()));
    let write_result = (|| -> Result<(), Box<dyn Error>> {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o755)
            .open(&temporary)?;
        file.write_all(&binary)?;
        file.sync_all()?;
        drop(file);
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o755))?;
        fs::rename(&temporary, &executable)?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temporary);
        return Err(format!(
            "could not replace {}: {error}; reinstall from {} if the binary is not writable",
            executable.display(),
            latest.url
        )
        .into());
    }
    Ok(format!(
        "Updated rumahl-package from {} to {}. Restart the command to use the new version.",
        current_version(),
        latest.version
    ))
}

fn parse_options(
    arguments: impl IntoIterator<Item = String>,
) -> Result<HashMap<String, String>, Box<dyn Error>> {
    let mut options = HashMap::new();
    let mut arguments = arguments.into_iter();
    while let Some(name) = arguments.next() {
        if !name.starts_with("--") {
            return Err(format!("unexpected argument '{name}'").into());
        }
        let value = arguments
            .next()
            .ok_or_else(|| format!("option {name} is missing its value"))?;
        if options.insert(name.clone(), value).is_some() {
            return Err(format!("option {name} was provided more than once").into());
        }
    }
    Ok(options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_release_and_compares_versions() {
        let release = parse_release(
            r#"{
                "tag_name": "rumahl-package-v0.1.2",
                "html_url": "https://github.com/rumahl/rumahl-package/releases/tag/rumahl-package-v0.1.2",
                "assets": [
                    {"name": "rumahl-package-linux-x86_64", "browser_download_url": "https://example.invalid/bin"},
                    {"name": "SHA256SUMS", "browser_download_url": "https://example.invalid/sums"}
                ]
            }"#,
        )
        .expect("release parses");
        assert_eq!(release.version, "0.1.2");
        assert_eq!(release.tag, "rumahl-package-v0.1.2");
        assert_eq!(release.assets.len(), 2);
        assert!(is_newer("0.1.2", "0.1.1"));
        assert!(!is_newer("0.1.1", "0.1.1"));
        assert!(!is_newer("0.1.0", "0.1.1"));
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
    }

    #[test]
    fn reads_expected_checksum_line() {
        let sums = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  rumahl-package-linux-x86_64\n";
        assert_eq!(
            expected_sha256(sums, "rumahl-package-linux-x86_64").as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert_eq!(expected_sha256(sums, "other"), None);
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
