//! Signed publisher-key registration requests for independent publishers.
//!
//! The publisher keeps the private Ed25519 key and signs a small registration
//! document proving possession of the key. The maintainer records the public
//! key in the root-signed store trust document; no private key is ever sent to
//! the store or a bot.

use std::error::Error;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use rumahl_core::PublisherId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::sign::{PackageSignError, PackageSigner};
use crate::signature::valid_key_id;

/// Marker and version of the signed publisher registration document.
pub const PUBLISHER_REGISTRATION_KIND: &str = "rumahl.publisher-registration.v1";
/// Upper bound for one registration document.
pub const MAX_PUBLISHER_REGISTRATION_BYTES: usize = 8 * 1024;
const FORMAT_VERSION: u32 = 1;
const ED25519_PUBLIC_KEY_LENGTH: usize = 32;
const ED25519_SIGNATURE_LENGTH: usize = 64;

#[derive(Debug)]
pub enum PublisherRegistrationError {
    TooLarge,
    Malformed(serde_json::Error),
    UnsupportedFormatVersion(u32),
    WrongKind,
    InvalidPublisherId,
    InvalidKeyId,
    InvalidGithubAccount,
    InvalidGithubOrg,
    InvalidCreatedAt,
    InvalidPublicKeyEncoding(base64::DecodeError),
    InvalidPublicKeyLength,
    InvalidPublicKey,
    InvalidProofEncoding(base64::DecodeError),
    InvalidProofLength,
    InvalidProof,
    Serialize(serde_json::Error),
    Sign(PackageSignError),
    Clock,
}

impl fmt::Display for PublisherRegistrationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => write!(
                formatter,
                "publisher registration exceeds the {} byte limit",
                MAX_PUBLISHER_REGISTRATION_BYTES
            ),
            Self::Malformed(error) => {
                write!(formatter, "publisher registration is malformed: {error}")
            }
            Self::UnsupportedFormatVersion(version) => write!(
                formatter,
                "unsupported publisher registration format version {version}"
            ),
            Self::WrongKind => write!(
                formatter,
                "document is not a {PUBLISHER_REGISTRATION_KIND} request"
            ),
            Self::InvalidPublisherId => write!(formatter, "publisher id is invalid"),
            Self::InvalidKeyId => write!(formatter, "key id is invalid"),
            Self::InvalidGithubAccount => write!(formatter, "GitHub account is invalid"),
            Self::InvalidGithubOrg => write!(formatter, "GitHub organization is invalid"),
            Self::InvalidCreatedAt => {
                write!(formatter, "createdAt must be a positive Unix timestamp")
            }
            Self::InvalidPublicKeyEncoding(error) => {
                write!(formatter, "public key is not valid base64url: {error}")
            }
            Self::InvalidPublicKeyLength => write!(
                formatter,
                "public key must decode to {ED25519_PUBLIC_KEY_LENGTH} bytes"
            ),
            Self::InvalidPublicKey => write!(formatter, "public key is not a valid Ed25519 key"),
            Self::InvalidProofEncoding(error) => {
                write!(
                    formatter,
                    "registration proof is not valid base64url: {error}"
                )
            }
            Self::InvalidProofLength => write!(
                formatter,
                "registration proof must decode to {ED25519_SIGNATURE_LENGTH} bytes"
            ),
            Self::InvalidProof => write!(formatter, "registration proof does not verify"),
            Self::Serialize(error) => write!(
                formatter,
                "publisher registration could not be encoded: {error}"
            ),
            Self::Sign(error) => write!(
                formatter,
                "publisher registration could not be signed: {error}"
            ),
            Self::Clock => write!(formatter, "system clock is unavailable for createdAt"),
        }
    }
}

impl Error for PublisherRegistrationError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Malformed(error) | Self::Serialize(error) => Some(error),
            Self::InvalidPublicKeyEncoding(error) | Self::InvalidProofEncoding(error) => {
                Some(error)
            }
            Self::Sign(error) => Some(error),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawPublisherRegistration {
    format_version: u32,
    kind: String,
    publisher_id: String,
    key_id: String,
    public_key: String,
    github_account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    github_org: Option<String>,
    created_at: u64,
    proof: String,
}

/// A parsed and verified publisher registration request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublisherRegistration {
    publisher_id: String,
    key_id: String,
    public_key: [u8; ED25519_PUBLIC_KEY_LENGTH],
    public_key_encoded: String,
    github_account: String,
    github_org: Option<String>,
    created_at: u64,
    proof: [u8; ED25519_SIGNATURE_LENGTH],
}

impl PublisherRegistration {
    /// Builds and signs a registration request with the publisher's own key.
    pub fn create(
        signer: &PackageSigner,
        publisher_id: &str,
        github_account: &str,
        github_org: Option<&str>,
        created_at: u64,
    ) -> Result<Self, PublisherRegistrationError> {
        let publisher = PublisherId::parse(publisher_id)
            .map_err(|_| PublisherRegistrationError::InvalidPublisherId)?;
        let key_id = signer.key_id();
        if !valid_key_id(key_id) {
            return Err(PublisherRegistrationError::InvalidKeyId);
        }
        let github_account = valid_github_login(github_account)
            .ok_or(PublisherRegistrationError::InvalidGithubAccount)?
            .to_owned();
        let github_org = match github_org {
            Some(value) => Some(
                valid_github_login(value)
                    .ok_or(PublisherRegistrationError::InvalidGithubOrg)?
                    .to_owned(),
            ),
            None => None,
        };
        if created_at == 0 {
            return Err(PublisherRegistrationError::InvalidCreatedAt);
        }
        let public_key = signer.public_key();
        let public_key_encoded = URL_SAFE_NO_PAD.encode(public_key);
        let document = canonical_document(
            publisher.as_str(),
            key_id,
            &public_key_encoded,
            &github_account,
            github_org.as_deref(),
            created_at,
        );
        let proof = signer.sign_raw(document.as_bytes());
        Ok(Self {
            publisher_id: publisher.as_str().to_owned(),
            key_id: key_id.to_owned(),
            public_key,
            public_key_encoded,
            github_account,
            github_org,
            created_at,
            proof,
        })
    }

    /// Parses a request and verifies its proof of possession signature.
    pub fn verify(bytes: &[u8]) -> Result<Self, PublisherRegistrationError> {
        if bytes.len() > MAX_PUBLISHER_REGISTRATION_BYTES {
            return Err(PublisherRegistrationError::TooLarge);
        }
        let raw: RawPublisherRegistration =
            serde_json::from_slice(bytes).map_err(PublisherRegistrationError::Malformed)?;
        if raw.format_version != FORMAT_VERSION {
            return Err(PublisherRegistrationError::UnsupportedFormatVersion(
                raw.format_version,
            ));
        }
        if raw.kind != PUBLISHER_REGISTRATION_KIND {
            return Err(PublisherRegistrationError::WrongKind);
        }
        let publisher = PublisherId::parse(&raw.publisher_id)
            .map_err(|_| PublisherRegistrationError::InvalidPublisherId)?;
        if !valid_key_id(&raw.key_id) {
            return Err(PublisherRegistrationError::InvalidKeyId);
        }
        let github_account = valid_github_login(&raw.github_account)
            .ok_or(PublisherRegistrationError::InvalidGithubAccount)?
            .to_owned();
        let github_org = match raw.github_org.as_deref() {
            Some(value) => Some(
                valid_github_login(value)
                    .ok_or(PublisherRegistrationError::InvalidGithubOrg)?
                    .to_owned(),
            ),
            None => None,
        };
        if raw.created_at == 0 {
            return Err(PublisherRegistrationError::InvalidCreatedAt);
        }
        let public_key_bytes = URL_SAFE_NO_PAD
            .decode(&raw.public_key)
            .map_err(PublisherRegistrationError::InvalidPublicKeyEncoding)?;
        let public_key: [u8; ED25519_PUBLIC_KEY_LENGTH] = public_key_bytes
            .try_into()
            .map_err(|_| PublisherRegistrationError::InvalidPublicKeyLength)?;
        let verifying_key = VerifyingKey::from_bytes(&public_key)
            .map_err(|_| PublisherRegistrationError::InvalidPublicKey)?;
        let proof_bytes = URL_SAFE_NO_PAD
            .decode(&raw.proof)
            .map_err(PublisherRegistrationError::InvalidProofEncoding)?;
        let proof: [u8; ED25519_SIGNATURE_LENGTH] = proof_bytes
            .try_into()
            .map_err(|_| PublisherRegistrationError::InvalidProofLength)?;
        let canonical = canonical_document(
            publisher.as_str(),
            &raw.key_id,
            &raw.public_key,
            &github_account,
            github_org.as_deref(),
            raw.created_at,
        );
        verifying_key
            .verify(canonical.as_bytes(), &Signature::from_bytes(&proof))
            .map_err(|_| PublisherRegistrationError::InvalidProof)?;
        Ok(Self {
            publisher_id: publisher.as_str().to_owned(),
            key_id: raw.key_id,
            public_key,
            public_key_encoded: raw.public_key,
            github_account,
            github_org,
            created_at: raw.created_at,
            proof,
        })
    }

    pub fn publisher_id(&self) -> &str {
        &self.publisher_id
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    pub fn public_key(&self) -> &[u8; ED25519_PUBLIC_KEY_LENGTH] {
        &self.public_key
    }

    pub fn public_key_encoded(&self) -> &str {
        &self.public_key_encoded
    }

    pub fn github_account(&self) -> &str {
        &self.github_account
    }

    pub fn github_org(&self) -> Option<&str> {
        self.github_org.as_deref()
    }

    pub fn created_at(&self) -> u64 {
        self.created_at
    }

    /// Trust-store key entry for this registration.
    pub fn trust_entry(&self) -> Value {
        json!({
            "keyId": self.key_id,
            "publisherId": self.publisher_id,
            "publicKey": self.public_key_encoded,
        })
    }

    pub fn to_json_value(&self) -> Value {
        let mut value = json!({
            "formatVersion": FORMAT_VERSION,
            "kind": PUBLISHER_REGISTRATION_KIND,
            "publisherId": self.publisher_id,
            "keyId": self.key_id,
            "publicKey": self.public_key_encoded,
            "githubAccount": self.github_account,
            "createdAt": self.created_at,
            "proof": URL_SAFE_NO_PAD.encode(self.proof),
        });
        if let Some(org) = &self.github_org {
            value["githubOrg"] = json!(org);
        }
        value
    }

    pub fn to_json_bytes(&self) -> Result<Vec<u8>, PublisherRegistrationError> {
        serde_json::to_vec_pretty(&self.to_json_value())
            .map_err(PublisherRegistrationError::Serialize)
    }
}

/// Returns the current Unix timestamp in seconds for `createdAt`.
pub fn current_unix_seconds() -> Result<u64, PublisherRegistrationError> {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| PublisherRegistrationError::Clock)?
        .as_secs();
    if seconds == 0 {
        return Err(PublisherRegistrationError::Clock);
    }
    Ok(seconds)
}

/// Canonical UTF-8 bytes covered by the registration proof signature.
pub fn canonical_document(
    publisher_id: &str,
    key_id: &str,
    public_key: &str,
    github_account: &str,
    github_org: Option<&str>,
    created_at: u64,
) -> String {
    format!(
        "{PUBLISHER_REGISTRATION_KIND}\npublisherId={publisher_id}\nkeyId={key_id}\npublicKey={public_key}\ngithubAccount={github_account}\ngithubOrg={}\ncreatedAt={created_at}\n",
        github_org.unwrap_or("")
    )
}

fn valid_github_login(value: &str) -> Option<&str> {
    let valid = !value.is_empty()
        && value.len() <= 39
        && !value.starts_with('-')
        && !value.ends_with('-')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    valid.then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GeneratedKey;

    fn signer() -> PackageSigner {
        let key = GeneratedKey::generate("com.example-2026-1").unwrap();
        key.key_store().signer().unwrap()
    }

    #[test]
    fn creates_and_verifies_a_publisher_registration() {
        let signer = signer();
        let registration = PublisherRegistration::create(
            &signer,
            "com.example",
            "alice",
            Some("example-org"),
            1_800_000_000,
        )
        .unwrap();
        let bytes = registration.to_json_bytes().unwrap();
        let parsed = PublisherRegistration::verify(&bytes).unwrap();
        assert_eq!(parsed, registration);
        assert_eq!(parsed.publisher_id(), "com.example");
        assert_eq!(parsed.key_id(), "com.example-2026-1");
        assert_eq!(parsed.github_account(), "alice");
        assert_eq!(parsed.github_org(), Some("example-org"));
        assert_eq!(
            parsed.trust_entry(),
            json!({
                "keyId": "com.example-2026-1",
                "publisherId": "com.example",
                "publicKey": URL_SAFE_NO_PAD.encode(signer.public_key()),
            })
        );
    }

    #[test]
    fn rejects_tampering_and_missing_github_identity() {
        let signer = signer();
        let registration =
            PublisherRegistration::create(&signer, "com.example", "alice", None, 1_800_000_000)
                .unwrap();
        let mut value = registration.to_json_value();
        value["publisherId"] = json!("com.other");
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(matches!(
            PublisherRegistration::verify(&bytes),
            Err(PublisherRegistrationError::InvalidProof)
        ));

        let mut value = registration.to_json_value();
        value["githubAccount"] = json!("-bad-");
        let bytes = serde_json::to_vec(&value).unwrap();
        assert!(matches!(
            PublisherRegistration::verify(&bytes),
            Err(PublisherRegistrationError::InvalidGithubAccount)
        ));
    }

    #[test]
    fn canonical_document_is_stable_and_versioned() {
        let first = canonical_document("com.example", "key-1", "abc", "alice", None, 1_800_000_000);
        let second =
            canonical_document("com.example", "key-1", "abc", "alice", None, 1_800_000_000);
        assert_eq!(first, second);
        assert!(first.starts_with("rumahl.publisher-registration.v1\n"));
        assert!(first.contains("\ngithubOrg=\n"));
        assert!(first.ends_with("createdAt=1800000000\n"));
    }
}
