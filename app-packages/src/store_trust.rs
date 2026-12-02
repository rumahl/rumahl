use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const STATE_VERSION: u32 = 1;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RootKeysDocument {
    format_version: u32,
    root_keys: Vec<RootKey>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RootKey {
    key_id: String,
    public_key: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct TrustDocument {
    format_version: u32,
    version: u64,
    expires: String,
    catalog_keys: Vec<CatalogKey>,
    publisher_keys: Vec<PublisherKey>,
    #[serde(default)]
    revoked_keys: Vec<String>,
    #[serde(default)]
    revoked_publishers: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct CatalogKey {
    pub key_id: String,
    pub public_key: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PublisherKey {
    key_id: String,
    publisher_id: String,
    public_key: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SignatureEnvelope {
    format_version: u32,
    key_id: String,
    signature: String,
}

/// The package trust store format read by `rumahl-app-packages`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoreFile {
    format_version: u32,
    keys: Vec<PublisherKey>,
    #[serde(default)]
    revoked_publishers: Vec<String>,
    #[serde(default)]
    revoked_keys: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct StoredState {
    format_version: u32,
    version: u64,
    sha256: String,
    checked_at: u64,
    expires: String,
    #[serde(default)]
    catalog_keys: Vec<CatalogKey>,
}

/// Result of a verified install: serialized runtime store and anti-rollback state.
#[derive(Debug)]
pub struct Installed {
    pub store: Vec<u8>,
    pub state: Vec<u8>,
    pub version: u64,
    pub expires: String,
    pub publisher_keys: usize,
    pub catalog_keys: usize,
}

#[derive(Debug)]
pub enum StoreTrustError {
    Unavailable,
    Untrusted(&'static str),
    Expired,
    Rollback { stored: u64, offered: u64 },
    VersionReuse,
    Invalid(&'static str),
    Io(String),
}

impl std::error::Error for StoreTrustError {}

impl std::fmt::Display for StoreTrustError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable => write!(formatter, "store trust metadata unavailable"),
            Self::Untrusted(reason) => {
                write!(formatter, "untrusted store trust metadata: {reason}")
            }
            Self::Expired => write!(formatter, "store trust metadata expired"),
            Self::Rollback { stored, offered } => {
                write!(
                    formatter,
                    "store trust rollback: stored {stored}, offered {offered}"
                )
            }
            Self::VersionReuse => write!(
                formatter,
                "store trust version reused with different content"
            ),
            Self::Invalid(reason) => write!(formatter, "invalid store trust metadata: {reason}"),
            Self::Io(error) => write!(formatter, "store trust I/O: {error}"),
        }
    }
}

/// Parses the fixed `YYYY-MM-DDTHH:MM:SSZ` form into epoch seconds.
fn parse_timestamp(value: &str) -> Option<u64> {
    let bytes = value.as_bytes();
    if bytes.len() != 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || bytes[19] != b'Z'
    {
        return None;
    }
    let number = |start: usize, end: usize| -> Option<i64> {
        std::str::from_utf8(&bytes[start..end]).ok()?.parse().ok()
    };
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    if !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }
    // Howard Hinnant's days-from-civil algorithm.
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second;
    u64::try_from(seconds).ok()
}

fn verify_root_signature(
    document: &[u8],
    signature: &[u8],
    roots: &[u8],
) -> Result<SignatureEnvelope, StoreTrustError> {
    let roots: RootKeysDocument = serde_json::from_slice(roots)
        .map_err(|_| StoreTrustError::Untrusted("root key document is malformed"))?;
    if roots.format_version != 1 {
        return Err(StoreTrustError::Untrusted("unsupported root key format"));
    }
    let envelope: SignatureEnvelope = serde_json::from_slice(signature)
        .map_err(|_| StoreTrustError::Untrusted("signature envelope is malformed"))?;
    if envelope.format_version != 1 {
        return Err(StoreTrustError::Untrusted("unsupported signature format"));
    }
    let key = roots
        .root_keys
        .iter()
        .find(|key| key.key_id == envelope.key_id)
        .ok_or(StoreTrustError::Untrusted("unknown root key"))?;
    let public = URL_SAFE_NO_PAD
        .decode(&key.public_key)
        .map_err(|_| StoreTrustError::Untrusted("malformed root key"))?;
    let public: [u8; 32] = public
        .try_into()
        .map_err(|_| StoreTrustError::Untrusted("malformed root key"))?;
    let verifying = VerifyingKey::from_bytes(&public)
        .map_err(|_| StoreTrustError::Untrusted("invalid root key"))?;
    let signature = URL_SAFE_NO_PAD
        .decode(&envelope.signature)
        .map_err(|_| StoreTrustError::Untrusted("malformed signature"))?;
    let signature: [u8; 64] = signature
        .try_into()
        .map_err(|_| StoreTrustError::Untrusted("malformed signature"))?;
    verifying
        .verify(document, &Signature::from_bytes(&signature))
        .map_err(|_| StoreTrustError::Untrusted("invalid signature"))?;
    Ok(envelope)
}

fn merge(built_in: &StoreFile, document: &TrustDocument) -> Result<StoreFile, StoreTrustError> {
    let revoked_keys: Vec<String> = document
        .revoked_keys
        .iter()
        .chain(built_in.revoked_keys.iter())
        .cloned()
        .collect();
    let revoked_publishers: Vec<String> = document
        .revoked_publishers
        .iter()
        .chain(built_in.revoked_publishers.iter())
        .cloned()
        .collect();
    let mut keys: BTreeMap<String, PublisherKey> = BTreeMap::new();
    for key in built_in.keys.iter().chain(document.publisher_keys.iter()) {
        if revoked_keys.contains(&key.key_id) || revoked_publishers.contains(&key.publisher_id) {
            continue;
        }
        match keys.get(&key.key_id) {
            Some(existing)
                if existing.public_key != key.public_key
                    || existing.publisher_id != key.publisher_id =>
            {
                return Err(StoreTrustError::Invalid("conflicting publisher key"));
            }
            Some(_) => {}
            None => {
                keys.insert(key.key_id.clone(), key.clone());
            }
        }
    }
    Ok(StoreFile {
        format_version: 1,
        keys: keys.into_values().collect(),
        revoked_publishers,
        revoked_keys,
    })
}

/// Verifies the document and produces the runtime store. Pure so tests can
/// exercise rollback, expiry and revocation without network or disk.
fn evaluate(
    document_bytes: &[u8],
    signature_bytes: &[u8],
    roots: &[u8],
    built_in: &StoreFile,
    stored: Option<&StoredState>,
    now: u64,
) -> Result<(StoreFile, StoredState, TrustDocument), StoreTrustError> {
    verify_root_signature(document_bytes, signature_bytes, roots)?;
    let document: TrustDocument = serde_json::from_slice(document_bytes)
        .map_err(|_| StoreTrustError::Invalid("document is malformed"))?;
    if document.format_version != 1 {
        return Err(StoreTrustError::Invalid("unsupported format"));
    }
    if document.version < 1 {
        return Err(StoreTrustError::Invalid("version is missing"));
    }
    let expires = parse_timestamp(&document.expires).ok_or(StoreTrustError::Invalid(
        "expires is not an RFC 3339 UTC timestamp",
    ))?;
    if expires <= now {
        return Err(StoreTrustError::Expired);
    }
    let sha256 = Sha256::digest(document_bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    if let Some(stored) = stored {
        if document.version < stored.version {
            return Err(StoreTrustError::Rollback {
                stored: stored.version,
                offered: document.version,
            });
        }
        if document.version == stored.version && sha256 != stored.sha256 {
            return Err(StoreTrustError::VersionReuse);
        }
        if document.version == stored.version && sha256 == stored.sha256 {
            return Ok((merge(built_in, &document)?, stored.clone(), document));
        }
    }
    let store = merge(built_in, &document)?;
    let state = StoredState {
        format_version: STATE_VERSION,
        version: document.version,
        sha256,
        checked_at: now,
        expires: document.expires.clone(),
        catalog_keys: document.catalog_keys.clone(),
    };
    Ok((store, state, document))
}

/// Verifies the metadata and returns the runtime trust store and anti-rollback
/// state bytes.
///
/// The caller (the root host-config broker) owns the files: reading the root
/// keys, the built-in store and the stored state, then writing the result. The
/// unprivileged platform can only trigger a refresh, not write the trust store.
pub fn install(
    document: &[u8],
    signature: &[u8],
    roots: &[u8],
    built_in: &[u8],
    stored: Option<&[u8]>,
    now: u64,
) -> Result<Installed, StoreTrustError> {
    let built_in: StoreFile = if built_in.is_empty() {
        StoreFile::default()
    } else {
        serde_json::from_slice(built_in)
            .map_err(|_| StoreTrustError::Invalid("built-in trust store is malformed"))?
    };
    let stored: Option<StoredState> = match stored {
        Some(bytes) => Some(
            serde_json::from_slice(bytes)
                .map_err(|_| StoreTrustError::Invalid("stored state is corrupt"))?,
        ),
        None => None,
    };
    let (store, state, document) =
        evaluate(document, signature, roots, &built_in, stored.as_ref(), now)?;
    let publisher_keys = store.keys.len();
    let store = serde_json::to_vec_pretty(&store)
        .map_err(|_| StoreTrustError::Invalid("cannot serialize trust store"))?;
    let state = serde_json::to_vec_pretty(&state)
        .map_err(|_| StoreTrustError::Invalid("cannot serialize state"))?;
    Ok(Installed {
        store,
        state,
        version: document.version,
        expires: document.expires,
        publisher_keys,
        catalog_keys: document.catalog_keys.len(),
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CatalogState {
    pub format_version: u32,
    pub version: u64,
    pub sha256: String,
    pub checked_at: u64,
    pub expires: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogHeader {
    catalog_version: u64,
    expires: String,
}

#[derive(Debug)]
pub struct CatalogVerified {
    pub version: u64,
    pub expires: String,
    pub sha256: String,
}

/// Verifies the signed catalog for the official store and returns the new
/// anti-rollback state. `catalog_keys` come from the root-signed trust state.
pub fn verify_catalog(
    document: &[u8],
    signature: &[u8],
    catalog_keys: &[CatalogKey],
    stored: Option<&[u8]>,
    now: u64,
) -> Result<CatalogVerified, StoreTrustError> {
    let envelope: SignatureEnvelope = serde_json::from_slice(signature)
        .map_err(|_| StoreTrustError::Invalid("catalog signature is malformed"))?;
    if envelope.format_version != 1 {
        return Err(StoreTrustError::Invalid(
            "unsupported catalog signature format",
        ));
    }
    let key = catalog_keys
        .iter()
        .find(|key| key.key_id == envelope.key_id)
        .ok_or(StoreTrustError::Invalid(
            "catalog signing key is not authorized",
        ))?;
    let public = URL_SAFE_NO_PAD
        .decode(&key.public_key)
        .map_err(|_| StoreTrustError::Invalid("catalog signing key is malformed"))?;
    let public: [u8; 32] = public
        .try_into()
        .map_err(|_| StoreTrustError::Invalid("catalog signing key is malformed"))?;
    let verifying = VerifyingKey::from_bytes(&public)
        .map_err(|_| StoreTrustError::Invalid("catalog signing key is invalid"))?;
    let signature_bytes = URL_SAFE_NO_PAD
        .decode(&envelope.signature)
        .map_err(|_| StoreTrustError::Invalid("catalog signature is malformed"))?;
    let signature_bytes: [u8; 64] = signature_bytes
        .try_into()
        .map_err(|_| StoreTrustError::Invalid("catalog signature is malformed"))?;
    verifying
        .verify(document, &Signature::from_bytes(&signature_bytes))
        .map_err(|_| StoreTrustError::Invalid("invalid catalog signature"))?;

    let header: CatalogHeader = serde_json::from_slice(document)
        .map_err(|_| StoreTrustError::Invalid("catalog header is malformed"))?;
    if header.catalog_version < 1 {
        return Err(StoreTrustError::Invalid("catalog version is missing"));
    }
    let expires = parse_timestamp(&header.expires)
        .ok_or(StoreTrustError::Invalid("catalog expiry is malformed"))?;
    if expires <= now {
        return Err(StoreTrustError::Expired);
    }
    let sha256 = Sha256::digest(document)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    if let Some(bytes) = stored {
        let stored: CatalogState = serde_json::from_slice(bytes)
            .map_err(|_| StoreTrustError::Invalid("stored catalog state is corrupt"))?;
        if header.catalog_version < stored.version {
            return Err(StoreTrustError::Rollback {
                stored: stored.version,
                offered: header.catalog_version,
            });
        }
        if header.catalog_version == stored.version && sha256 != stored.sha256 {
            return Err(StoreTrustError::VersionReuse);
        }
    }
    Ok(CatalogVerified {
        version: header.catalog_version,
        expires: header.expires,
        sha256,
    })
}

/// Reads the catalog keys authorized by the last verified trust document.
pub fn catalog_keys(state: &[u8]) -> Result<Vec<CatalogKey>, StoreTrustError> {
    let state: StoredState = serde_json::from_slice(state)
        .map_err(|_| StoreTrustError::Invalid("stored state is corrupt"))?;
    Ok(state.catalog_keys)
}

/// Serializes the accepted catalog state for the broker to write.
pub fn catalog_state(verified: &CatalogVerified, now: u64) -> Result<Vec<u8>, StoreTrustError> {
    serde_json::to_vec_pretty(&CatalogState {
        format_version: 1,
        version: verified.version,
        sha256: verified.sha256.clone(),
        checked_at: now,
        expires: verified.expires.clone(),
    })
    .map_err(|_| StoreTrustError::Invalid("cannot serialize catalog state"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn signing() -> SigningKey {
        SigningKey::from_bytes(&[9_u8; 32])
    }

    fn roots(signing: &SigningKey) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "formatVersion": 1,
            "rootKeys": [{
                "keyId": "root-1",
                "publicKey": URL_SAFE_NO_PAD.encode(signing.verifying_key().as_bytes()),
            }]
        }))
        .unwrap()
    }

    fn document(version: u64, expires: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "formatVersion": 1,
            "version": version,
            "expires": expires,
            "catalogKeys": [{"keyId": "catalog-1", "publicKey": "catalog"}],
            "publisherKeys": [
                {"keyId": "new-1", "publisherId": "com.example", "publicKey": "new"},
                {"keyId": "gone-1", "publisherId": "com.gone", "publicKey": "gone"}
            ],
            "revokedKeys": ["gone-1"],
            "revokedPublishers": []
        }))
        .unwrap()
    }

    fn envelope(signing: &SigningKey, bytes: &[u8]) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "formatVersion": 1,
            "keyId": "root-1",
            "signature": URL_SAFE_NO_PAD.encode(signing.sign(bytes).to_bytes()),
        }))
        .unwrap()
    }

    fn built_in() -> StoreFile {
        StoreFile {
            format_version: 1,
            keys: vec![PublisherKey {
                key_id: "built-in-1".to_owned(),
                publisher_id: "com.rumahl".to_owned(),
                public_key: "built".to_owned(),
            }],
            revoked_publishers: Vec::new(),
            revoked_keys: Vec::new(),
        }
    }

    #[test]
    fn timestamps_parse_and_reject_bad_values() {
        assert_eq!(parse_timestamp("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_timestamp("2026-12-02T00:00:00Z"), Some(1_796_169_600));
        assert_eq!(parse_timestamp("2026-12-02 00:00:00"), None);
        assert_eq!(parse_timestamp("2026-13-02T00:00:00Z"), None);
    }

    #[test]
    fn a_signed_document_merges_and_revokes() {
        let signing = signing();
        let bytes = document(3, "2027-01-01T00:00:00Z");
        let (store, state, _) = evaluate(
            &bytes,
            &envelope(&signing, &bytes),
            &roots(&signing),
            &built_in(),
            None,
            1_700_000_000,
        )
        .unwrap();
        assert_eq!(state.version, 3);
        assert_eq!(store.keys.len(), 2);
        assert!(store.keys.iter().any(|key| key.key_id == "built-in-1"));
        assert!(store.keys.iter().any(|key| key.key_id == "new-1"));
        assert!(!store.keys.iter().any(|key| key.key_id == "gone-1"));
    }

    #[test]
    fn rollback_reuse_and_expiry_are_rejected() {
        let signing = signing();
        let older = document(2, "2027-01-01T00:00:00Z");
        let newer = document(4, "2027-01-01T00:00:00Z");
        let (_, state, _) = evaluate(
            &newer,
            &envelope(&signing, &newer),
            &roots(&signing),
            &built_in(),
            None,
            1_700_000_000,
        )
        .unwrap();
        assert!(matches!(
            evaluate(
                &older,
                &envelope(&signing, &older),
                &roots(&signing),
                &built_in(),
                Some(&state),
                1_700_000_000
            ),
            Err(StoreTrustError::Rollback { .. })
        ));
        let same = document(4, "2027-01-02T00:00:00Z");
        assert!(matches!(
            evaluate(
                &same,
                &envelope(&signing, &same),
                &roots(&signing),
                &built_in(),
                Some(&state),
                1_700_000_000
            ),
            Err(StoreTrustError::VersionReuse)
        ));
        let expired = document(5, "2020-01-01T00:00:00Z");
        assert!(matches!(
            evaluate(
                &expired,
                &envelope(&signing, &expired),
                &roots(&signing),
                &built_in(),
                Some(&state),
                1_700_000_000
            ),
            Err(StoreTrustError::Expired)
        ));
    }

    #[test]
    fn a_forged_or_unknown_signature_is_rejected() {
        let signing = signing();
        let bytes = document(1, "2027-01-01T00:00:00Z");
        let forged = envelope(&SigningKey::from_bytes(&[8_u8; 32]), &bytes);
        assert!(matches!(
            evaluate(
                &bytes,
                &forged,
                &roots(&signing),
                &built_in(),
                None,
                1_700_000_000
            ),
            Err(StoreTrustError::Untrusted(_))
        ));
    }

    #[test]
    fn conflicting_duplicate_keys_are_rejected() {
        let signing = signing();
        let mut document: serde_json::Value =
            serde_json::from_slice(&document(1, "2027-01-01T00:00:00Z")).unwrap();
        document["publisherKeys"] = serde_json::json!([
            {"keyId": "built-in-1", "publisherId": "com.rumahl", "publicKey": "different"}
        ]);
        let bytes = serde_json::to_vec(&document).unwrap();
        assert!(matches!(
            evaluate(
                &bytes,
                &envelope(&signing, &bytes),
                &roots(&signing),
                &built_in(),
                None,
                1_700_000_000
            ),
            Err(StoreTrustError::Invalid(_))
        ));
    }

    #[test]
    fn install_returns_serialized_store_and_state() {
        let signing = signing();
        let bytes = document(5, "2027-01-01T00:00:00Z");
        let built_in = serde_json::to_vec(&built_in()).unwrap();
        let installed = install(
            &bytes,
            &envelope(&signing, &bytes),
            &roots(&signing),
            &built_in,
            None,
            1_700_000_000,
        )
        .unwrap();
        assert_eq!(installed.version, 5);
        assert_eq!(installed.publisher_keys, 2);
        let state: serde_json::Value = serde_json::from_slice(&installed.state).unwrap();
        assert_eq!(state["version"], 5);
        let store: serde_json::Value = serde_json::from_slice(&installed.store).unwrap();
        assert!(store["keys"].as_array().is_some_and(|keys| keys.len() == 2));
    }

    fn catalog_signing() -> SigningKey {
        SigningKey::from_bytes(&[7_u8; 32])
    }

    fn catalog_keys(signing: &SigningKey) -> Vec<CatalogKey> {
        vec![CatalogKey {
            key_id: "catalog-1".to_owned(),
            public_key: URL_SAFE_NO_PAD.encode(signing.verifying_key().as_bytes()),
        }]
    }

    fn catalog_document(version: u64, expires: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "storeVersion": 1,
            "catalogVersion": version,
            "expires": expires,
            "apps": []
        }))
        .unwrap()
    }

    fn catalog_envelope(signing: &SigningKey, bytes: &[u8]) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "formatVersion": 1,
            "keyId": "catalog-1",
            "signature": URL_SAFE_NO_PAD.encode(signing.sign(bytes).to_bytes()),
        }))
        .unwrap()
    }

    #[test]
    fn a_signed_catalog_verifies_and_carries_anti_rollback_state() {
        let signing = catalog_signing();
        let bytes = catalog_document(7, "2027-01-01T00:00:00Z");
        let verified = verify_catalog(
            &bytes,
            &catalog_envelope(&signing, &bytes),
            &catalog_keys(&signing),
            None,
            1_700_000_000,
        )
        .unwrap();
        assert_eq!(verified.version, 7);
        let state = catalog_state(&verified, 1_700_000_000).unwrap();
        let state: CatalogState = serde_json::from_slice(&state).unwrap();
        assert_eq!(state.version, 7);

        let older = catalog_document(6, "2027-01-01T00:00:00Z");
        assert!(matches!(
            verify_catalog(
                &older,
                &catalog_envelope(&signing, &older),
                &catalog_keys(&signing),
                Some(&serde_json::to_vec(&state).unwrap()),
                1_700_000_000
            ),
            Err(StoreTrustError::Rollback { .. })
        ));
        let reused = catalog_document(7, "2027-01-02T00:00:00Z");
        assert!(matches!(
            verify_catalog(
                &reused,
                &catalog_envelope(&signing, &reused),
                &catalog_keys(&signing),
                Some(&serde_json::to_vec(&state).unwrap()),
                1_700_000_000
            ),
            Err(StoreTrustError::VersionReuse)
        ));
    }

    #[test]
    fn catalog_signatures_must_come_from_an_authorized_key() {
        let signing = catalog_signing();
        let bytes = catalog_document(1, "2027-01-01T00:00:00Z");
        assert!(
            verify_catalog(
                &bytes,
                &catalog_envelope(&SigningKey::from_bytes(&[6_u8; 32]), &bytes),
                &catalog_keys(&signing),
                None,
                1_700_000_000,
            )
            .is_err()
        );
        let expired = catalog_document(1, "2020-01-01T00:00:00Z");
        assert!(matches!(
            verify_catalog(
                &expired,
                &catalog_envelope(&signing, &expired),
                &catalog_keys(&signing),
                None,
                1_700_000_000
            ),
            Err(StoreTrustError::Expired)
        ));
    }
}
