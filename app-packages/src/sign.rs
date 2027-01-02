use std::error::Error;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signer, SigningKey};
use rumahl_core::{
    AppSettingDefault, AppSettingKind, InstallationId, PermissionScope, RuntimeEntrypointTarget,
    RuntimeKind,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::digest::{sha256_file, to_hex};
use crate::manifest::{
    MANIFEST_FILE, MAX_FILE_BYTES, MAX_PACKAGE_BYTES, PackageManifest, PackageManifestError,
};
use crate::signature::{SIGNATURE_FILE, valid_key_id};
use crate::verifier::{PackageVerificationError, collect_payload_files};

const KEYSTORE_TEMP_MODE: u32 = 0o600;
const KEYSTORE_FORMAT_VERSION: u32 = 1;
const ED25519_SEED_LENGTH: usize = 32;

/// Builds and signs a package manifest over the payload files under a root.
pub struct PackageSigner {
    key_id: String,
    signing_key: SigningKey,
}

/// A freshly generated Ed25519 key pair for package signing.
pub struct GeneratedKey {
    key_id: String,
    seed: [u8; ED25519_SEED_LENGTH],
}

/// A persistable signing key: key id plus the 32-byte Ed25519 seed.
pub struct KeyStore {
    key_id: String,
    seed: [u8; ED25519_SEED_LENGTH],
}

#[derive(Debug)]
pub enum PackageSignError {
    RootIsNotDirectory,
    Collection(PackageVerificationError),
    FileRead { path: String, source: io::Error },
    FileTooLarge(String),
    PackageTooLarge,
    Serialize(serde_json::Error),
    InvalidManifest(PackageManifestError),
    Write(io::Error),
    Random(getrandom::Error),
    InvalidKeyId,
    MalformedKeyStore(serde_json::Error),
    UnsupportedKeyStoreVersion,
    InvalidSeedEncoding(base64::DecodeError),
    InvalidSeedLength,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawKeyStore {
    format_version: u32,
    key_id: String,
    seed: String,
}

impl PackageSigner {
    pub fn from_seed(
        key_id: impl Into<String>,
        seed: &[u8; ED25519_SEED_LENGTH],
    ) -> Result<Self, PackageSignError> {
        let key_id = key_id.into();
        if !valid_key_id(&key_id) {
            return Err(PackageSignError::InvalidKeyId);
        }
        Ok(Self {
            key_id,
            signing_key: SigningKey::from_bytes(seed),
        })
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    pub fn public_key(&self) -> [u8; ED25519_SEED_LENGTH] {
        self.signing_key.verifying_key().to_bytes()
    }

    /// Signs arbitrary bytes and returns the raw 64-byte Ed25519 signature.
    pub fn sign_raw(&self, document: &[u8]) -> [u8; 64] {
        self.signing_key.sign(document).to_bytes()
    }

    /// Writes `package.json` and `package.sig.json` into `root`.
    ///
    /// File digests are recomputed from the current payload, so the caller's
    /// template only supplies identity and runtime metadata. The generated
    /// manifest is re-parsed before it is written, and both documents are
    /// published atomically.
    /// Signs arbitrary document bytes and returns the detached signature
    /// envelope document in the same format as `package.sig.json`.
    pub fn sign_bytes(&self, document: &[u8]) -> Result<Vec<u8>, PackageSignError> {
        let signature = self.signing_key.sign(document);
        let envelope = json!({
            "formatVersion": 1,
            "algorithm": "ed25519",
            "keyId": self.key_id,
            "signature": URL_SAFE_NO_PAD.encode(signature.to_bytes()),
        });
        serde_json::to_vec(&envelope).map_err(PackageSignError::Serialize)
    }

    pub fn sign(&self, root: &Path, template: &PackageManifest) -> Result<(), PackageSignError> {
        let metadata = fs::symlink_metadata(root)
            .map_err(|source| PackageSignError::Write(io::Error::new(source.kind(), source)))?;
        if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
            return Err(PackageSignError::RootIsNotDirectory);
        }

        let mut found = Vec::new();
        collect_payload_files(root, "", &mut found).map_err(PackageSignError::Collection)?;
        found.sort_by(|left, right| left.path.cmp(&right.path));

        let mut files = Vec::with_capacity(found.len());
        let mut total = 0_u64;
        for file in &found {
            if file.size > MAX_FILE_BYTES {
                return Err(PackageSignError::FileTooLarge(file.path.clone()));
            }
            total = total.saturating_add(file.size);
            if total > MAX_PACKAGE_BYTES {
                return Err(PackageSignError::PackageTooLarge);
            }
            let digest =
                sha256_file(&file.absolute).map_err(|source| PackageSignError::FileRead {
                    path: file.path.clone(),
                    source,
                })?;
            files.push(json!({
                "path": file.path,
                "size": file.size,
                "sha256": to_hex(&digest),
            }));
        }

        let manifest_bytes = serde_json::to_vec(&manifest_value(template, &files))
            .map_err(PackageSignError::Serialize)?;
        PackageManifest::from_bytes(&manifest_bytes).map_err(PackageSignError::InvalidManifest)?;
        write_atomic(&root.join(MANIFEST_FILE), &manifest_bytes)?;

        let signature = self.signing_key.sign(&manifest_bytes);
        let envelope = json!({
            "formatVersion": 1,
            "algorithm": "ed25519",
            "keyId": self.key_id,
            "signature": URL_SAFE_NO_PAD.encode(signature.to_bytes()),
        });
        let envelope_bytes = serde_json::to_vec(&envelope).map_err(PackageSignError::Serialize)?;
        write_atomic(&root.join(SIGNATURE_FILE), &envelope_bytes)
    }
}

impl GeneratedKey {
    pub fn generate(key_id: impl Into<String>) -> Result<Self, PackageSignError> {
        let key_id = key_id.into();
        if !valid_key_id(&key_id) {
            return Err(PackageSignError::InvalidKeyId);
        }
        let mut seed = [0_u8; ED25519_SEED_LENGTH];
        getrandom::fill(&mut seed).map_err(PackageSignError::Random)?;
        Ok(Self { key_id, seed })
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    pub fn seed(&self) -> &[u8; ED25519_SEED_LENGTH] {
        &self.seed
    }

    pub fn public_key(&self) -> [u8; ED25519_SEED_LENGTH] {
        SigningKey::from_bytes(&self.seed)
            .verifying_key()
            .to_bytes()
    }

    pub fn key_store(&self) -> KeyStore {
        KeyStore {
            key_id: self.key_id.clone(),
            seed: self.seed,
        }
    }
}

impl KeyStore {
    pub fn new(
        key_id: impl Into<String>,
        seed: [u8; ED25519_SEED_LENGTH],
    ) -> Result<Self, PackageSignError> {
        let key_id = key_id.into();
        if !valid_key_id(&key_id) {
            return Err(PackageSignError::InvalidKeyId);
        }
        Ok(Self { key_id, seed })
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, PackageSignError> {
        let raw: RawKeyStore =
            serde_json::from_slice(bytes).map_err(PackageSignError::MalformedKeyStore)?;
        if raw.format_version != KEYSTORE_FORMAT_VERSION {
            return Err(PackageSignError::UnsupportedKeyStoreVersion);
        }
        if !valid_key_id(&raw.key_id) {
            return Err(PackageSignError::InvalidKeyId);
        }
        let decoded = URL_SAFE_NO_PAD
            .decode(&raw.seed)
            .map_err(PackageSignError::InvalidSeedEncoding)?;
        let seed: [u8; ED25519_SEED_LENGTH] = decoded
            .try_into()
            .map_err(|_| PackageSignError::InvalidSeedLength)?;
        Ok(Self {
            key_id: raw.key_id,
            seed,
        })
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    pub fn seed(&self) -> &[u8; ED25519_SEED_LENGTH] {
        &self.seed
    }

    pub fn encode(&self) -> Result<Vec<u8>, PackageSignError> {
        serde_json::to_vec(&RawKeyStore {
            format_version: KEYSTORE_FORMAT_VERSION,
            key_id: self.key_id.clone(),
            seed: URL_SAFE_NO_PAD.encode(self.seed),
        })
        .map_err(PackageSignError::Serialize)
    }

    pub fn signer(&self) -> Result<PackageSigner, PackageSignError> {
        PackageSigner::from_seed(self.key_id.clone(), &self.seed)
    }

    pub fn sign_bytes(&self, document: &[u8]) -> Result<Vec<u8>, PackageSignError> {
        self.signer()?.sign_bytes(document)
    }
}

/// Writes a key store to `path` with owner-only permissions.
pub fn write_key_store(path: &Path, store: &KeyStore) -> Result<(), PackageSignError> {
    let bytes = store.encode()?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(KEYSTORE_TEMP_MODE)
        .open(path)
        .map_err(PackageSignError::Write)?;
    file.write_all(&bytes).map_err(PackageSignError::Write)?;
    file.sync_all().map_err(PackageSignError::Write)
}

/// Builds a trust store document for one publisher key.
pub fn trust_store_json(
    key_id: &str,
    publisher_id: &str,
    public_key: &[u8; ED25519_SEED_LENGTH],
) -> Value {
    json!({
        "formatVersion": 1,
        "keys": [{
            "keyId": key_id,
            "publisherId": publisher_id,
            "publicKey": URL_SAFE_NO_PAD.encode(public_key),
        }],
    })
}

fn manifest_value(manifest: &PackageManifest, files: &[Value]) -> Value {
    let runtime = manifest.app().runtime();
    let entrypoints = runtime
        .entrypoints()
        .iter()
        .map(|entrypoint| {
            let id = entrypoint.id().as_str();
            match entrypoint.target() {
                RuntimeEntrypointTarget::WebAsset(path) => {
                    json!({ "id": id, "kind": "web-asset", "path": path.as_str() })
                }
                RuntimeEntrypointTarget::ContainerArtifact(path) => {
                    json!({ "id": id, "kind": "container-artifact", "path": path.as_str() })
                }
                RuntimeEntrypointTarget::NativeArtifact(artifact) => {
                    json!({
                        "id": id,
                        "kind": "native-artifact",
                        "path": artifact.path().as_str(),
                        "abi": artifact.abi(),
                    })
                }
                RuntimeEntrypointTarget::Endpoint(endpoint) => {
                    let mut value = json!({
                        "id": id,
                        "kind": "endpoint",
                        "endpoint": endpoint.id().as_str(),
                    });
                    if let Some(service) = endpoint.service() {
                        value["service"] = json!(service.as_str());
                    }
                    if let Some(http) = endpoint.http() {
                        value["protocol"] = json!(http.protocol().as_str());
                        value["port"] = json!(http.port());
                        value["path"] = json!(http.path());
                        if let Some(health) = http.health_path() {
                            value["health"] = json!(health);
                        }
                    }
                    value
                }
            }
        })
        .collect::<Vec<_>>();

    let services = runtime
        .services()
        .iter()
        .map(|service| {
            let environment = service
                .environment()
                .iter()
                .map(|entry| match entry.value() {
                    rumahl_core::ContainerEnvironmentValue::Plain(value) => json!({
                        "name": entry.name().as_str(),
                        "value": value,
                    }),
                    rumahl_core::ContainerEnvironmentValue::Secret(secret) => json!({
                        "name": entry.name().as_str(),
                        "secret": secret.as_str(),
                    }),
                })
                .collect::<Vec<_>>();
            let mut value = json!({
                "id": service.id().as_str(),
                "image": service.image().as_str(),
                "environment": environment,
                "volumes": service
                    .volumes()
                    .iter()
                    .map(|volume| json!({
                        "name": volume.name().as_str(),
                        "path": volume.path().as_str(),
                        "readOnly": volume.read_only(),
                    }))
                    .collect::<Vec<_>>(),
                "dependsOn": service
                    .depends_on()
                    .iter()
                    .map(|dependency| dependency.as_str())
                    .collect::<Vec<_>>(),
                "ports": service
                    .ports()
                    .iter()
                    .map(|port| json!({
                        "container": port.container(),
                        "host": port.host(),
                        "protocol": port.protocol().as_str(),
                    }))
                    .collect::<Vec<_>>(),
                "capabilities": service
                    .capabilities()
                    .iter()
                    .map(|capability| capability.as_str())
                    .collect::<Vec<_>>(),
                "devices": service
                    .devices()
                    .iter()
                    .map(|device| device.as_path())
                    .collect::<Vec<_>>(),
                "sysctls": service
                    .sysctls()
                    .iter()
                    .map(|sysctl| json!({
                        "name": sysctl.name(),
                        "value": sysctl.value(),
                    }))
                    .collect::<Vec<_>>(),
                "network": service.network().as_str(),
                "user": service.user().as_str(),
                "readOnlyRootfs": service.read_only_rootfs(),
                "command": service.command(),
            });
            if let Some(kind) = service.service_kind() {
                value["serviceKind"] = json!(kind.as_str());
            }
            value["sharing"] = json!(service.sharing().as_str());
            if let Some(sharing_env) = service.sharing_env() {
                let mut env = serde_json::Map::new();
                if let Some(host) = sharing_env.host() {
                    env.insert("host".into(), json!(host.as_str()));
                }
                if let Some(port) = sharing_env.port() {
                    env.insert("port".into(), json!(port.as_str()));
                }
                if let Some(database) = sharing_env.database() {
                    env.insert("database".into(), json!(database.as_str()));
                }
                if let Some(user) = sharing_env.user() {
                    env.insert("user".into(), json!(user.as_str()));
                }
                if let Some(password) = sharing_env.password() {
                    env.insert("password".into(), json!(password.as_str()));
                }
                value["sharingEnv"] = Value::Object(env);
            }
            if let Some(version) = service.min_version() {
                value["minVersion"] = json!(version.to_string());
            }
            if let Some(version) = service.fixed_version() {
                value["fixedVersion"] = json!(version.to_string());
            }
            value
        })
        .collect::<Vec<_>>();

    let mut value = json!({
        "formatVersion": manifest.format_version(),
        "publisherId": manifest.publisher_id().as_str(),
        "app": {
            "appId": manifest.app().app_id().as_str(),
            "version": manifest.app().version().to_string(),
            "displayName": manifest.app().display_name(),
            "runtime": {
                "kind": runtime_kind_str(runtime.kind()),
                "services": services,
                "entrypoints": entrypoints,
            },
            "settings": manifest
                .app()
                .settings()
                .iter()
                .map(|setting| {
                    let mut value = json!({
                        "key": setting.key().as_str(),
                        "title": setting.title(),
                        "type": setting.kind().as_str(),
                        "required": setting.is_required(),
                    });
                    if let Some(description) = setting.description() {
                        value["description"] = json!(description);
                    }
                    if let Some(environment) = setting.environment() {
                        value["env"] = json!(environment.as_str());
                    }
                    if let Some(default) = setting.default_value() {
                        value["default"] = match default {
                            AppSettingDefault::Text(text)
                            | AppSettingDefault::Select(text) => json!(text),
                            AppSettingDefault::Number(text) => {
                                serde_json::from_str::<Value>(text).unwrap_or_else(|_| json!(text))
                            }
                            AppSettingDefault::Boolean(boolean) => json!(boolean),
                        };
                    }
                    if let AppSettingKind::Select { options } = setting.kind() {
                        value["options"] = json!(options
                            .iter()
                            .map(|option| json!({
                                "value": option.value(),
                                "label": option.label(),
                            }))
                            .collect::<Vec<_>>());
                    }
                    value
                })
                .collect::<Vec<_>>(),
            "lifecycle": manifest.app().lifecycle().as_str(),
            "permissions": manifest
                .app()
                .permissions()
                .iter()
                .map(|permission| {
                    let mut value = json!({
                        "id": permission.permission().as_str(),
                        "scope": scope_str(permission.requested_scope()),
                        "required": permission.required(),
                    });
                    if let Some(reason) = permission.reason() {
                        value["reason"] = json!(reason);
                    }
                    value
                })
                .collect::<Vec<_>>(),
            "providedCapabilities": manifest
                .app()
                .provided_capabilities()
                .iter()
                .map(|capability| json!(capability.as_str()))
                .collect::<Vec<_>>(),
            "connectors": manifest
                .app()
                .connectors()
                .iter()
                .map(|connector| json!({
                    "target": connector.target().as_str(),
                    "entrypoint": connector.entrypoint().as_str(),
                }))
                .collect::<Vec<_>>(),
            "surfaces": manifest
                .app()
                .surfaces()
                .iter()
                .map(|surface| json!({
                    "id": surface.id().as_str(),
                    "slot": surface.slot().as_str(),
                    "kind": surface.kind().as_str(),
                    "size": surface.size().as_str(),
                    "placement": surface.placement().as_str(),
                    "tone": surface.tone().as_str(),
                    "icon": surface.icon().as_str(),
                    "entrypoint": surface.entrypoint().map(|value| value.as_str()),
                }))
                .collect::<Vec<_>>(),
        },
        "files": files,
    });
    if let Some(icon) = manifest.icon() {
        value["icon"] = json!(icon);
    }
    if let Some(path) = manifest.icon_path() {
        value["iconPath"] = json!(path);
    }
    if let Some(icon) = manifest.store_icon() {
        value["storeIcon"] = json!(icon);
    }
    if let Some(path) = manifest.store_icon_path() {
        value["storeIconPath"] = json!(path);
    }
    if let Some(icon) = manifest.app().icon() {
        value["app"]["icon"] = json!(icon);
    }
    if let Some(path) = manifest.app().icon_path() {
        value["app"]["iconPath"] = json!(path);
    }
    if let Some(icon) = manifest.app().store_icon() {
        value["app"]["storeIcon"] = json!(icon);
    }
    if let Some(path) = manifest.app().store_icon_path() {
        value["app"]["storeIconPath"] = json!(path);
    }
    if let Some(stream) = manifest.app().stream_presentation() {
        let mut profile = json!({ "appEntrypoint": stream.app_entrypoint().as_str() });
        if let Some(size) = stream.preferred_size() {
            profile["preferredSize"] = json!({ "width": size.width(), "height": size.height() });
        }
        if let Some(rate) = stream.preferred_frame_rate() {
            profile["preferredFrameRate"] = json!(rate);
        }
        if let Some(version) = stream.min_engine_version() {
            profile["minEngineVersion"] = json!(version.to_string());
        }
        value["app"]["streamPresentation"] = profile;
    }
    if let Some(system) = manifest.app().system() {
        value["app"]["system"] = json!(system.as_str());
    }
    if let Some(provider) = manifest.app().service_provider() {
        value["app"]["service"] = json!({
            "kind": provider.kind().as_str(),
            "isolation": provider.isolation().as_str(),
        });
    }
    if let Some(distribution) = manifest.app().distribution() {
        let mut metadata = json!({
            "type": distribution.kind().as_str(),
            "redistribution": distribution.redistribution(),
        });
        if let Some(source) = distribution.source() {
            metadata["source"] = json!(source);
        }
        if let Some(package) = distribution.package() {
            metadata["package"] = json!(package);
        }
        if let Some(terms) = distribution.terms() {
            metadata["terms"] = json!(terms);
        }
        if let Some(key) = distribution.key() {
            metadata["key"] = json!(key);
        }
        if let Some(fingerprint) = distribution.key_fingerprint() {
            metadata["keyFingerprint"] = json!(fingerprint);
        }
        if let Some(executable) = distribution.executable() {
            metadata["executable"] = json!(executable);
        }
        value["app"]["distribution"] = metadata;
    }
    value
}

fn runtime_kind_str(kind: RuntimeKind) -> &'static str {
    match kind {
        RuntimeKind::Web => "web",
        RuntimeKind::Container => "container",
        RuntimeKind::Native => "native",
        RuntimeKind::Upstream => "upstream",
    }
}

fn scope_str(scope: PermissionScope) -> &'static str {
    match scope {
        PermissionScope::AppPrivate => "app-private",
        PermissionScope::UserOwn => "user-own",
        PermissionScope::UserSelected => "user-selected",
        PermissionScope::Explicit => "explicit",
        PermissionScope::FamilyShared => "family-shared",
        PermissionScope::System => "system",
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), PackageSignError> {
    let parent: PathBuf = path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("package");
    let temporary = parent.join(format!(".{file_name}.tmp-{}", InstallationId::new()));

    {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)
            .map_err(PackageSignError::Write)?;
        file.write_all(bytes).map_err(PackageSignError::Write)?;
        file.sync_all().map_err(PackageSignError::Write)?;
    }

    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(PackageSignError::Write(error));
    }
    Ok(())
}

impl fmt::Display for PackageSignError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RootIsNotDirectory => write!(f, "package root is not a directory"),
            Self::Collection(error) => {
                write!(f, "package payload could not be enumerated: {error}")
            }
            Self::FileRead { path, source } => {
                write!(f, "package file '{path}' could not be read: {source}")
            }
            Self::FileTooLarge(path) => write!(f, "package file '{path}' exceeds the size limit"),
            Self::PackageTooLarge => write!(f, "package payload exceeds the size limit"),
            Self::Serialize(error) => write!(f, "package manifest could not be encoded: {error}"),
            Self::InvalidManifest(error) => {
                write!(f, "generated package manifest is invalid: {error}")
            }
            Self::Write(error) => write!(f, "package document could not be written: {error}"),
            Self::Random(error) => write!(f, "signing key could not be generated: {error}"),
            Self::InvalidKeyId => write!(f, "signing key id is invalid"),
            Self::MalformedKeyStore(error) => write!(f, "key store is malformed: {error}"),
            Self::UnsupportedKeyStoreVersion => {
                write!(f, "key store format version is not supported")
            }
            Self::InvalidSeedEncoding(error) => {
                write!(f, "key store seed is not valid base64: {error}")
            }
            Self::InvalidSeedLength => write!(f, "key store seed must decode to 32 bytes"),
        }
    }
}

impl Error for PackageSignError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Collection(error) => Some(error),
            Self::FileRead { source, .. } => Some(source),
            Self::Serialize(error) => Some(error),
            Self::InvalidManifest(error) => Some(error),
            Self::Write(error) => Some(error),
            Self::Random(error) => Some(error),
            Self::MalformedKeyStore(error) => Some(error),
            Self::InvalidSeedEncoding(error) => Some(error),
            Self::RootIsNotDirectory
            | Self::FileTooLarge(_)
            | Self::PackageTooLarge
            | Self::InvalidKeyId
            | Self::UnsupportedKeyStoreVersion
            | Self::InvalidSeedLength => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::signature::TrustStore;
    use crate::verifier::{PackageVerificationError, PackageVerifier};

    use super::*;

    fn template(runtime_kind: &str) -> PackageManifest {
        let runtime = match runtime_kind {
            "web" => {
                r#"{ "kind": "web", "entrypoints": [ { "id": "main", "kind": "web-asset", "path": "frontend/index.html" } ] }"#
            }
            _ => {
                r#"{ "kind": "container", "entrypoints": [ { "id": "service", "kind": "container-artifact", "path": "runtime/server.oci" }, { "id": "main", "kind": "endpoint", "endpoint": "web" } ] }"#
            }
        };
        let value = json!({
            "formatVersion": 1,
            "publisherId": "com.rumahl",
            "app": {
                "appId": "com.rumahl.notes",
                "version": "1.0.0",
                "displayName": "Notes",
                "runtime": serde_json::from_str::<Value>(runtime).unwrap(),
            },
        });
        PackageManifest::from_bytes(&serde_json::to_vec(&value).unwrap()).unwrap()
    }

    fn key() -> PackageSigner {
        PackageSigner::from_seed("key-1", &[7_u8; 32]).unwrap()
    }

    #[test]
    fn signs_and_verifies_a_web_package() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir_all(directory.path().join("frontend")).unwrap();
        fs::write(
            directory.path().join("frontend/index.html"),
            b"<html>notes</html>",
        )
        .unwrap();

        key().sign(directory.path(), &template("web")).unwrap();

        let trust = trust_store_json("key-1", "com.rumahl", &key().public_key()).to_string();
        let trust = TrustStore::from_bytes(trust.as_bytes()).unwrap();
        let verified = PackageVerifier::new(trust)
            .verify(directory.path())
            .unwrap();

        assert_eq!(verified.files().len(), 1);
        assert_eq!(verified.signing_key_id(), "key-1");
    }

    #[test]
    fn signs_and_verifies_a_streamed_app_profile() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir_all(directory.path().join("runtime")).unwrap();
        fs::write(directory.path().join("runtime/server.oci"), b"fixture").unwrap();

        let value = json!({
            "formatVersion": 1,
            "publisherId": "com.rumahl",
            "app": {
                "appId": "com.rumahl.stream-demo",
                "version": "1.0.0",
                "displayName": "Stream demo",
                "runtime": { "kind": "container", "entrypoints": [
                    { "id": "desktop", "kind": "container-artifact", "path": "runtime/server.oci" }
                ] },
                "streamPresentation": {
                    "appEntrypoint": "desktop",
                    "preferredSize": { "width": 1280, "height": 720 },
                    "preferredFrameRate": 30
                }
            },
            "files": []
        });
        let manifest = PackageManifest::from_bytes(&serde_json::to_vec(&value).unwrap()).unwrap();
        let signer = key();
        signer.sign(directory.path(), &manifest).unwrap();
        let trust = trust_store_json("key-1", "com.rumahl", &signer.public_key()).to_string();
        PackageVerifier::new(TrustStore::from_bytes(trust.as_bytes()).unwrap())
            .verify(directory.path())
            .unwrap();

        let signed: Value =
            serde_json::from_slice(&fs::read(directory.path().join(MANIFEST_FILE)).unwrap())
                .unwrap();
        assert_eq!(
            signed["app"]["streamPresentation"],
            value["app"]["streamPresentation"]
        );
        let signed_manifest =
            PackageManifest::from_bytes(&serde_json::to_vec(&signed).unwrap()).unwrap();
        assert_eq!(
            signed_manifest.app().stream_presentation(),
            manifest.app().stream_presentation()
        );
    }

    #[test]
    fn signs_the_distribution_metadata_into_the_manifest() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir_all(directory.path().join("runtime")).unwrap();
        fs::write(directory.path().join("runtime/server.oci"), b"fixture").unwrap();
        let value = json!({
            "formatVersion": 1,
            "publisherId": "com.rumahl",
            "app": {
                "appId": "com.rumahl.chrome",
                "version": "1.0.0",
                "displayName": "Chrome",
                "runtime": { "kind": "container", "entrypoints": [
                    { "id": "desktop", "kind": "container-artifact", "path": "runtime/server.oci" }
                ] },
                "distribution": {
                    "type": "upstream",
                    "redistribution": false,
                    "source": "https://dl.google.com/linux/chrome/deb/",
                    "package": "google-chrome-stable",
                    "terms": "https://www.google.com/chrome/terms/",
                    "key": "https://dl.google.com/linux/linux_signing_key.pub",
                    "keyFingerprint": "EB4C1BFD4F042F6DDDCCEC917721F63BD38B4796",
                    "executable": "opt/google/chrome/google-chrome"
                }
            },
            "files": []
        });
        let manifest = PackageManifest::from_bytes(&serde_json::to_vec(&value).unwrap()).unwrap();
        let signer = key();
        signer.sign(directory.path(), &manifest).unwrap();
        let signed: Value =
            serde_json::from_slice(&fs::read(directory.path().join(MANIFEST_FILE)).unwrap())
                .unwrap();
        assert_eq!(signed["app"]["distribution"], value["app"]["distribution"]);
    }

    #[test]
    fn signs_artwork_hints_into_the_manifest() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir_all(directory.path().join("frontend")).unwrap();
        fs::write(
            directory.path().join("frontend/index.html"),
            b"<html>notes</html>",
        )
        .unwrap();
        let value = json!({
            "formatVersion": 1,
            "publisherId": "com.rumahl",
            "app": {
                "appId": "com.rumahl.notes",
                "version": "1.0.0",
                "displayName": "Notes",
                "runtime": { "kind": "web", "entrypoints": [
                    { "id": "main", "kind": "web-asset", "path": "frontend/index.html" }
                ] },
                "icon": "data:image/png;base64,AAAA",
                "iconPath": "assets/app.png",
                "storeIcon": "data:image/png;base64,BBBB",
                "storeIconPath": "assets/store.png"
            },
            "icon": "data:image/svg+xml;base64,CCCC",
            "storeIconPath": "assets/top-store.png",
            "files": []
        });
        let manifest = PackageManifest::from_bytes(&serde_json::to_vec(&value).unwrap()).unwrap();
        let signer = key();
        signer.sign(directory.path(), &manifest).unwrap();
        let signed: Value =
            serde_json::from_slice(&fs::read(directory.path().join(MANIFEST_FILE)).unwrap())
                .unwrap();
        assert_eq!(signed["app"]["icon"], value["app"]["icon"]);
        assert_eq!(signed["app"]["iconPath"], value["app"]["iconPath"]);
        assert_eq!(signed["app"]["storeIcon"], value["app"]["storeIcon"]);
        assert_eq!(
            signed["app"]["storeIconPath"],
            value["app"]["storeIconPath"]
        );
        assert_eq!(signed["icon"], value["icon"]);
        assert_eq!(signed["storeIconPath"], value["storeIconPath"]);
        let reloaded = PackageManifest::from_bytes(&serde_json::to_vec(&signed).unwrap()).unwrap();
        assert_eq!(
            reloaded.app().store_icon(),
            Some("data:image/png;base64,BBBB")
        );
        assert_eq!(reloaded.app().store_icon_path(), Some("assets/store.png"));
        assert_eq!(reloaded.store_icon_path(), Some("assets/top-store.png"));
    }

    #[test]
    fn signs_the_system_kind_into_the_manifest() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir_all(directory.path().join("runtime")).unwrap();
        fs::write(directory.path().join("runtime/engine"), b"fixture").unwrap();
        let value = json!({
            "formatVersion": 1,
            "publisherId": "com.rumahl",
            "app": {
                "appId": "com.rumahl.streaming",
                "version": "1.0.0",
                "displayName": "Streaming Engine",
                "runtime": { "kind": "native", "entrypoints": [
                    { "id": "engine", "kind": "native-artifact", "path": "runtime/engine" }
                ] },
                "lifecycle": "always-on",
                "system": "service"
            },
            "files": []
        });
        let manifest = PackageManifest::from_bytes(&serde_json::to_vec(&value).unwrap()).unwrap();
        key().sign(directory.path(), &manifest).unwrap();
        let signed: Value =
            serde_json::from_slice(&fs::read(directory.path().join(MANIFEST_FILE)).unwrap())
                .unwrap();
        assert_eq!(signed["app"]["system"], "service");
    }

    #[test]
    fn system_packages_require_the_system_trust_store() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir_all(directory.path().join("runtime")).unwrap();
        fs::write(directory.path().join("runtime/engine"), b"fixture").unwrap();
        let value = json!({
            "formatVersion": 1,
            "publisherId": "com.rumahl",
            "app": {
                "appId": "com.rumahl.streaming",
                "version": "1.0.0",
                "displayName": "Streaming Engine",
                "runtime": { "kind": "native", "entrypoints": [
                    { "id": "engine", "kind": "native-artifact", "path": "runtime/engine" }
                ] },
                "lifecycle": "always-on",
                "system": "service"
            },
            "files": []
        });
        let manifest = PackageManifest::from_bytes(&serde_json::to_vec(&value).unwrap()).unwrap();
        let signer = key();
        signer.sign(directory.path(), &manifest).unwrap();
        let trust = trust_store_json("key-1", "com.rumahl", &signer.public_key()).to_string();

        let normal = PackageVerifier::new(TrustStore::from_bytes(trust.as_bytes()).unwrap());
        assert!(matches!(
            normal.verify(directory.path()),
            Err(crate::PackageVerificationError::SystemTrustStoreMissing)
        ));

        let with_system = PackageVerifier::new(TrustStore::from_bytes(trust.as_bytes()).unwrap())
            .with_system_store(TrustStore::from_bytes(trust.as_bytes()).unwrap());
        with_system.verify(directory.path()).unwrap();
    }

    #[test]
    fn signs_package_settings_into_the_manifest() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir_all(directory.path().join("frontend")).unwrap();
        fs::write(
            directory.path().join("frontend/index.html"),
            b"<html>notes</html>",
        )
        .unwrap();
        let manifest = PackageManifest::from_bytes(
            br#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.notes","version":"1.0.0","displayName":"Notes","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"frontend/index.html"}]},"settings":[{"key":"mode","title":"Mode","description":"Pick one","type":"select","options":[{"value":"a","label":"A"}],"required":true}]},"files":[]}"#,
        )
        .unwrap();

        key().sign(directory.path(), &manifest).unwrap();

        let written = fs::read(directory.path().join(MANIFEST_FILE)).unwrap();
        let reloaded = PackageManifest::from_bytes(&written).unwrap();
        let settings = reloaded.app().settings();
        assert_eq!(settings.len(), 1);
        assert_eq!(settings[0].key().as_str(), "mode");
        assert_eq!(settings[0].kind().as_str(), "select");
        assert_eq!(settings[0].description(), Some("Pick one"));
        assert!(settings[0].is_required());
    }

    #[test]
    fn signs_native_artifact_metadata_into_the_manifest() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir_all(directory.path().join("runtime")).unwrap();
        fs::write(directory.path().join("runtime/app"), b"binary").unwrap();
        let manifest = PackageManifest::from_bytes(
            br#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.native","version":"1.0.0","displayName":"Native","runtime":{"kind":"native","entrypoints":[{"id":"main","kind":"native-artifact","path":"runtime/app","abi":"aarch64-unknown-linux-musl"}]}},"files":[]}"#,
        )
        .unwrap();

        key().sign(directory.path(), &manifest).unwrap();

        let written = fs::read(directory.path().join(MANIFEST_FILE)).unwrap();
        let reloaded = PackageManifest::from_bytes(&written).unwrap();
        let artifact = reloaded.app().runtime().entrypoints()[0]
            .target()
            .native_artifact()
            .unwrap();
        assert_eq!(artifact.abi(), "aarch64-unknown-linux-musl");
        assert_eq!(artifact.path().as_str(), "runtime/app");
    }

    #[test]
    fn signs_container_endpoint_metadata_into_the_manifest() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir_all(directory.path().join("runtime")).unwrap();
        fs::write(directory.path().join("runtime/server.oci"), b"image").unwrap();
        let manifest = PackageManifest::from_bytes(
            br#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.cloud","version":"1.0.0","displayName":"Cloud","runtime":{"kind":"container","entrypoints":[{"id":"service","kind":"container-artifact","path":"runtime/server.oci"},{"id":"main","kind":"endpoint","endpoint":"web","protocol":"http","port":8080,"path":"/app","health":"/app/health"}]}},"files":[]}"#,
        )
        .unwrap();

        key().sign(directory.path(), &manifest).unwrap();

        let written = fs::read(directory.path().join(MANIFEST_FILE)).unwrap();
        let reloaded = PackageManifest::from_bytes(&written).unwrap();
        let (id, http) = reloaded.app().runtime().container_http_endpoint().unwrap();
        assert_eq!(id.as_str(), "main");
        assert_eq!(http.port(), 8080);
        assert_eq!(http.path(), "/app");
        assert_eq!(http.health_path(), Some("/app/health"));
    }

    #[test]
    fn recomputes_digests_after_content_change() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir_all(directory.path().join("runtime")).unwrap();
        fs::write(directory.path().join("runtime/server.oci"), b"first").unwrap();

        let signer = key();
        signer
            .sign(directory.path(), &template("container"))
            .unwrap();

        fs::write(directory.path().join("runtime/server.oci"), b"second").unwrap();
        signer
            .sign(directory.path(), &template("container"))
            .unwrap();

        let trust = trust_store_json("key-1", "com.rumahl", &signer.public_key()).to_string();
        let trust = TrustStore::from_bytes(trust.as_bytes()).unwrap();
        PackageVerifier::new(trust)
            .verify(directory.path())
            .unwrap();
    }

    #[test]
    fn rejects_symlinked_payload_when_signing() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir_all(directory.path().join("frontend")).unwrap();
        let outside = directory.path().join("outside.html");
        fs::write(&outside, b"<html>outside</html>").unwrap();
        std::os::unix::fs::symlink(&outside, directory.path().join("frontend/index.html")).unwrap();

        let error = key().sign(directory.path(), &template("web")).unwrap_err();
        assert!(matches!(error, PackageSignError::Collection(_)));
    }

    #[test]
    fn revoked_publishers_and_keys_cannot_verify_a_package() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir_all(directory.path().join("frontend")).unwrap();
        fs::write(
            directory.path().join("frontend/index.html"),
            b"<html>notes</html>",
        )
        .unwrap();
        key().sign(directory.path(), &template("web")).unwrap();

        let mut publisher = trust_store_json("key-1", "com.rumahl", &key().public_key());
        publisher["revokedPublishers"] = json!(["com.rumahl"]);
        let trust = TrustStore::from_bytes(publisher.to_string().as_bytes()).unwrap();
        assert!(matches!(
            PackageVerifier::new(trust).verify(directory.path()),
            Err(PackageVerificationError::RevokedPublisher)
        ));

        let mut signing_key = trust_store_json("key-1", "com.rumahl", &key().public_key());
        signing_key["revokedKeys"] = json!(["key-1"]);
        let trust = TrustStore::from_bytes(signing_key.to_string().as_bytes()).unwrap();
        assert!(matches!(
            PackageVerifier::new(trust).verify(directory.path()),
            Err(PackageVerificationError::RevokedSigningKey)
        ));
    }

    #[test]
    fn key_store_round_trips() {
        let generated = GeneratedKey::generate("key-1").unwrap();
        let encoded = generated.key_store().encode().unwrap();
        let parsed = KeyStore::parse(&encoded).unwrap();

        assert_eq!(parsed.key_id(), "key-1");
        assert_eq!(parsed.seed(), generated.seed());
    }
    #[test]
    fn signs_package_surfaces_into_the_manifest() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir_all(directory.path().join("frontend")).unwrap();
        fs::write(
            directory.path().join("frontend/index.html"),
            b"<html>clock</html>",
        )
        .unwrap();
        let manifest = PackageManifest::from_bytes(
            br#"{"formatVersion":1,"publisherId":"com.rumahl","app":{"appId":"com.rumahl.clock","version":"1.0.0","displayName":"Clock","runtime":{"kind":"web","entrypoints":[{"id":"main","kind":"web-asset","path":"frontend/index.html"}]},"surfaces":[{"id":"com.rumahl.clock.desktop","slot":"both","kind":"companion","size":"medium","placement":"bottom-right","tone":"accent","icon":"pulse","entrypoint":"main"}]},"files":[]}"#,
        )
        .unwrap();

        key().sign(directory.path(), &manifest).unwrap();

        let written = fs::read(directory.path().join(MANIFEST_FILE)).unwrap();
        let reloaded = PackageManifest::from_bytes(&written).unwrap();
        let app = reloaded.to_app_manifest().unwrap();
        assert_eq!(app.surfaces().len(), 1);
        assert_eq!(app.surfaces()[0].id().as_str(), "com.rumahl.clock.desktop");
        assert_eq!(app.surfaces()[0].kind().as_str(), "companion");
        assert_eq!(
            app.surfaces()[0].entrypoint().map(|value| value.as_str()),
            Some("main")
        );
    }

    #[test]
    fn signs_service_provider_settings_env_defaults_and_min_engine_version() {
        let directory = tempfile::tempdir().unwrap();
        let value = json!({
            "formatVersion": 1,
            "publisherId": "com.rumahl",
            "app": {
                "appId": "com.rumahl.cloud",
                "version": "1.0.0",
                "displayName": "Cloud",
                "runtime": {
                    "kind": "container",
                    "services": [{
                        "id": "database",
                        "serviceKind": "postgresql",
                        "sharing": "optional",
                        "image": "docker.io/library/postgres@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                        "environment": [{ "name": "POSTGRES_PASSWORD", "secret": "admin-password" }],
                        "volumes": [{ "name": "data", "path": "/var/lib/postgresql/data" }]
                    }],
                    "entrypoints": []
                },
                "service": { "kind": "postgresql", "isolation": "database" },
                "lifecycle": "always-on",
                "settings": [
                    { "key": "mode", "title": "Mode", "type": "select", "options": [{"value": "a", "label": "A"}], "env": "APP_MODE", "default": "a" },
                    { "key": "retries", "title": "Retries", "type": "number", "env": "APP_RETRIES", "default": 3 }
                ]
            },
            "files": []
        });
        let manifest = PackageManifest::from_bytes(&serde_json::to_vec(&value).unwrap()).unwrap();
        key().sign(directory.path(), &manifest).unwrap();
        let signed: Value =
            serde_json::from_slice(&fs::read(directory.path().join(MANIFEST_FILE)).unwrap())
                .unwrap();
        assert_eq!(signed["app"]["service"], value["app"]["service"]);
        assert_eq!(signed["app"]["settings"][0]["env"], "APP_MODE");
        assert_eq!(signed["app"]["settings"][0]["default"], "a");
        assert_eq!(signed["app"]["settings"][1]["env"], "APP_RETRIES");
        assert_eq!(signed["app"]["settings"][1]["default"], 3);
        assert_eq!(
            signed["app"]["runtime"]["services"][0]["serviceKind"],
            "postgresql"
        );
        assert_eq!(
            signed["app"]["runtime"]["services"][0]["sharing"],
            "optional"
        );
        assert_eq!(
            signed["app"]["runtime"]["services"][0]["environment"],
            value["app"]["runtime"]["services"][0]["environment"]
        );
        assert_eq!(
            signed["app"]["runtime"]["services"][0]["volumes"][0]["name"],
            "data"
        );
        assert_eq!(
            signed["app"]["runtime"]["services"][0]["volumes"][0]["path"],
            "/var/lib/postgresql/data"
        );
        let reloaded = PackageManifest::from_bytes(&serde_json::to_vec(&signed).unwrap()).unwrap();
        assert_eq!(reloaded.app().runtime().services().len(), 1);
        assert_eq!(
            reloaded.app().runtime().services()[0]
                .service_kind()
                .unwrap()
                .as_str(),
            "postgresql"
        );
        assert_eq!(
            reloaded
                .app()
                .service_provider()
                .unwrap()
                .isolation()
                .as_str(),
            "database"
        );
    }

    #[test]
    fn signs_the_minimum_stream_engine_version_into_the_manifest() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir_all(directory.path().join("runtime")).unwrap();
        fs::write(directory.path().join("runtime/server.oci"), b"fixture").unwrap();
        let value = json!({
            "formatVersion": 1,
            "publisherId": "com.rumahl",
            "app": {
                "appId": "com.rumahl.stream-demo",
                "version": "1.0.0",
                "displayName": "Stream demo",
                "runtime": {
                    "kind": "container",
                    "entrypoints": [
                        { "id": "desktop", "kind": "container-artifact", "path": "runtime/server.oci" }
                    ]
                },
                "streamPresentation": {
                    "appEntrypoint": "desktop",
                    "minEngineVersion": "1.2.3"
                }
            },
            "files": []
        });
        let manifest = PackageManifest::from_bytes(&serde_json::to_vec(&value).unwrap()).unwrap();
        key().sign(directory.path(), &manifest).unwrap();
        let signed: Value =
            serde_json::from_slice(&fs::read(directory.path().join(MANIFEST_FILE)).unwrap())
                .unwrap();
        assert_eq!(
            signed["app"]["streamPresentation"]["minEngineVersion"],
            "1.2.3"
        );
    }
}
