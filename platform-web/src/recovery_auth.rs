//! Independent Recovery Environment (RRE) password and session handling.
//!
//! The recovery environment must remain usable when the normal account,
//! session or role store cannot be opened. Its verifier lives in a dedicated
//! dedicated file outside `accounts.sqlite`; the browser receives a
//! signed, expiring recovery-only cookie instead of an OS session cookie.

use base64::Engine as _;
use rand::{Rng, RngExt};
use rumahl_account_auth::{Argon2idPasswordEngine, Password, PasswordHashRecord};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

pub const RECOVERY_COOKIE: &str = "__Host-rumahl_rre";
pub const DEFAULT_AUTH_FILE: &str = "/var/lib/rumahl/recovery-auth.json";

pub fn auth_file_path_from_env() -> PathBuf {
    std::env::var_os("RUMAHL_RECOVERY_AUTH_FILE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_AUTH_FILE))
}
pub const RECOVERY_SESSION_SECONDS: u64 = 12 * 60 * 60;
const AUTH_VERSION: u64 = 1;
const MAX_AUTH_FILE_BYTES: u64 = 8 * 1024;
const MAX_PASSWORD_CHARS: usize = 1024;
const MIN_PASSWORD_CHARS: usize = 15;
const MAX_FAILURES: u32 = 5;
const LOCKOUT_SECONDS: u64 = 30;
const PASSWORD_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";

#[derive(Debug)]
pub enum RecoveryAuthError {
    NotConfigured,
    Invalid,
    Throttled { retry_after: u64 },
    Unavailable,
}

impl RecoveryAuthError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotConfigured => "recovery-password-not-configured",
            Self::Invalid => "invalid-recovery-password",
            Self::Throttled { .. } => "too-many-attempts",
            Self::Unavailable => "recovery-auth-unavailable",
        }
    }

    pub fn retry_after(&self) -> Option<u64> {
        match self {
            Self::Throttled { retry_after } => Some(*retry_after),
            _ => None,
        }
    }
}

#[derive(Clone, serde::Deserialize, serde::Serialize)]
struct AuthDocument {
    version: u64,
    #[serde(rename = "passwordHash")]
    password_hash: String,
    #[serde(rename = "sessionSecret")]
    session_secret: String,
}

struct AttemptState {
    failures: u32,
    locked_until: u64,
}

pub struct RecoveryAuth {
    path: PathBuf,
    attempts: Mutex<AttemptState>,
}

impl std::fmt::Debug for RecoveryAuth {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RecoveryAuth")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Accepts the generated, dashed password with spaces, lowercase or without
/// dashes, while writing and verifying the exact same canonical value.
pub fn canonicalize_password(input: &str) -> Option<String> {
    let filtered: String = input
        .chars()
        .filter(|character| !character.is_whitespace() && *character != '-')
        .collect();
    if filtered.is_empty() || filtered.chars().count() > MAX_PASSWORD_CHARS {
        return None;
    }
    Some(filtered.to_ascii_uppercase())
}

/// Generates a five-group password (Xxxx-Xxxx-Xxxx-Xxxx-Xxxx) from an alphabet
/// that avoids visually ambiguous characters. Used once during device setup.
pub fn generate_password() -> String {
    let mut rng = rand::rng();
    let mut groups = Vec::with_capacity(5);
    for _ in 0..5 {
        let mut group = String::with_capacity(4);
        for _ in 0..4 {
            let index = rng.random_range(0..PASSWORD_ALPHABET.len());
            group.push(PASSWORD_ALPHABET[index] as char);
        }
        groups.push(group);
    }
    groups.join("-")
}

fn secret_bytes(document: &AuthDocument) -> Result<[u8; 32], RecoveryAuthError> {
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(&document.session_secret)
        .map_err(|_| RecoveryAuthError::Unavailable)?;
    decoded
        .try_into()
        .map_err(|_| RecoveryAuthError::Unavailable)
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > block.len() {
        let digest = Sha256::digest(key);
        block[..digest.len()].copy_from_slice(&digest);
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|byte| byte ^ 0x36));
    inner.update(message);
    let inner_digest = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(block.map(|byte| byte ^ 0x5c));
    outer.update(inner_digest);
    let digest = outer.finalize();
    let mut result = [0u8; 32];
    result.copy_from_slice(&digest);
    result
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

fn sign_session(secret: &[u8; 32], expires_at: u64) -> Result<String, RecoveryAuthError> {
    let mut nonce_bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut nonce_bytes);
    let nonce = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(nonce_bytes);
    let payload = format!("v1.{expires_at}.{nonce}");
    let signature = hmac_sha256(secret, payload.as_bytes());
    Ok(format!(
        "{payload}.{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(signature)
    ))
}

impl RecoveryAuth {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            attempts: Mutex::new(AttemptState {
                failures: 0,
                locked_until: 0,
            }),
        }
    }

    pub fn from_env() -> Self {
        Self::new(auth_file_path_from_env())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn load_document(&self) -> Result<AuthDocument, RecoveryAuthError> {
        let metadata = fs::symlink_metadata(&self.path).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                RecoveryAuthError::NotConfigured
            } else {
                RecoveryAuthError::Unavailable
            }
        })?;
        if !metadata.file_type().is_file() || metadata.len() > MAX_AUTH_FILE_BYTES {
            return Err(RecoveryAuthError::Unavailable);
        }
        let bytes = fs::read(&self.path).map_err(|_| RecoveryAuthError::Unavailable)?;
        let document: AuthDocument =
            serde_json::from_slice(&bytes).map_err(|_| RecoveryAuthError::Unavailable)?;
        if document.version != AUTH_VERSION {
            return Err(RecoveryAuthError::Unavailable);
        }
        PasswordHashRecord::parse(document.password_hash.clone())
            .map_err(|_| RecoveryAuthError::Unavailable)?;
        let _ = secret_bytes(&document)?;
        Ok(document)
    }

    pub fn is_configured(&self) -> bool {
        self.load_document().is_ok()
    }

    /// Returns the remaining lockout time in seconds, if login is throttled.
    pub fn lockout_remaining(&self) -> u64 {
        let Ok(mut attempts) = self.attempts.lock() else {
            return LOCKOUT_SECONDS;
        };
        let now = now_seconds();
        if attempts.locked_until > now {
            return attempts.locked_until - now;
        }
        attempts.locked_until = 0;
        0
    }

    fn record_success(&self) {
        if let Ok(mut attempts) = self.attempts.lock() {
            attempts.failures = 0;
            attempts.locked_until = 0;
        }
    }

    fn record_failure(&self) -> Option<u64> {
        let Ok(mut attempts) = self.attempts.lock() else {
            return Some(LOCKOUT_SECONDS);
        };
        attempts.failures = attempts.failures.saturating_add(1);
        if attempts.failures >= MAX_FAILURES {
            attempts.failures = 0;
            attempts.locked_until = now_seconds() + LOCKOUT_SECONDS;
            return Some(LOCKOUT_SECONDS);
        }
        None
    }

    pub fn verify_password(&self, candidate: &str) -> Result<(), RecoveryAuthError> {
        let remaining = self.lockout_remaining();
        if remaining > 0 {
            return Err(RecoveryAuthError::Throttled {
                retry_after: remaining,
            });
        }
        let document = self.load_document()?;
        let canonical = canonicalize_password(candidate).ok_or(RecoveryAuthError::Invalid)?;
        let prepared = Password::prepare(canonical).map_err(|_| RecoveryAuthError::Invalid)?;
        let record = PasswordHashRecord::parse(document.password_hash)
            .map_err(|_| RecoveryAuthError::Unavailable)?;
        let engine = Argon2idPasswordEngine::new();
        let verified = engine
            .verify(&prepared, &record)
            .map_err(|_| RecoveryAuthError::Unavailable)?;
        if verified {
            self.record_success();
            Ok(())
        } else if let Some(retry_after) = self.record_failure() {
            Err(RecoveryAuthError::Throttled { retry_after })
        } else {
            Err(RecoveryAuthError::Invalid)
        }
    }

    pub fn issue_session(&self) -> Result<(String, u64), RecoveryAuthError> {
        let document = self.load_document()?;
        let secret = secret_bytes(&document)?;
        let expires_at = now_seconds() + RECOVERY_SESSION_SECONDS;
        let token = sign_session(&secret, expires_at)?;
        Ok((token, RECOVERY_SESSION_SECONDS))
    }

    pub fn verify_session(&self, token: &str) -> Result<bool, RecoveryAuthError> {
        if token.is_empty() || token.len() > 256 {
            return Ok(false);
        }
        let document = self.load_document()?;
        let secret = secret_bytes(&document)?;
        let mut parts = token.split('.');
        let (Some(version), Some(expiry), Some(nonce), Some(signature), None) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            return Ok(false);
        };
        if version != "v1" || nonce.is_empty() || nonce.len() > 64 {
            return Ok(false);
        }
        let Ok(expires_at) = expiry.parse::<u64>() else {
            return Ok(false);
        };
        let now = now_seconds();
        if expires_at <= now || expires_at > now + RECOVERY_SESSION_SECONDS + 60 {
            return Ok(false);
        }
        let Ok(signature) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(signature)
        else {
            return Ok(false);
        };
        let payload = format!("v1.{expiry}.{nonce}");
        let expected = hmac_sha256(&secret, payload.as_bytes());
        Ok(constant_time_eq(&signature, &expected))
    }

    pub fn lockout_status(&self) -> Option<u64> {
        let remaining = self.lockout_remaining();
        (remaining > 0).then_some(remaining)
    }
}

/// Writes a fresh Argon2id verifier and session secret to `path` atomically.
/// The platform service can read the resulting file when the provisioning
/// script grants group read access; it never stores the plaintext password.
pub fn write_password_file(path: &Path, password: &str) -> io::Result<()> {
    let canonical = canonicalize_password(password)
        .filter(|value| value.chars().count() >= MIN_PASSWORD_CHARS)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("recovery password must contain at least {MIN_PASSWORD_CHARS} characters"),
            )
        })?;
    let prepared = Password::prepare(canonical)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error.to_string()))?;
    let engine = Argon2idPasswordEngine::new();
    let record = engine
        .hash(&prepared)
        .map_err(|error| io::Error::other(error.to_string()))?;
    let mut secret = [0u8; 32];
    rand::rng().fill_bytes(&mut secret);
    let document = AuthDocument {
        version: AUTH_VERSION,
        password_hash: record.as_str().to_owned(),
        session_secret: base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(secret),
    };
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "auth path has no parent"))?;
    fs::create_dir_all(parent)?;
    let mut pending = tempfile::NamedTempFile::new_in(parent)?;
    pending.write_all(&serde_json::to_vec_pretty(&document)?)?;
    pending.as_file().sync_all()?;
    fs::set_permissions(pending.path(), fs::Permissions::from_mode(0o600))?;
    pending.persist(path).map_err(|error| error.error)?;
    if let Ok(directory) = fs::File::open(parent) {
        let _ = directory.sync_all();
    }
    Ok(())
}

/// Generates a strong password, stores its verifier and returns the plaintext
/// once so device setup can show it to the user.
pub fn generate_password_file(path: &Path) -> io::Result<String> {
    let password = Zeroizing::new(generate_password());
    write_password_file(path, &password)?;
    Ok(password.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_auth() -> (tempfile::TempDir, PathBuf) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("recovery-auth.json");
        (directory, path)
    }

    #[test]
    fn generated_password_has_five_readable_groups_and_writes_verifier() {
        let password = generate_password();
        assert_eq!(password.split('-').count(), 5);
        assert!(password.chars().all(|character| character == '-'
            || PASSWORD_ALPHABET.contains(&(character as u8))));
        assert!(!password.contains('0'));
        assert!(!password.contains('O'));
        assert!(!password.contains('1'));
    }

    #[test]
    fn password_file_verifies_dashed_or_plain_input_and_never_stores_plaintext() {
        let (_dir, path) = temp_auth();
        let password = generate_password_file(&path).unwrap();
        let contents = fs::read_to_string(&path).unwrap();
        assert!(!contents.contains(&password.replace('-', "")));
        assert!(!contents.contains(&password));
        assert!(contents.contains("$argon2id$"));
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let auth = RecoveryAuth::new(&path);
        assert!(auth.verify_password(&password).is_ok());
        assert!(
            auth.verify_password(&password.replace('-', "").to_lowercase())
                .is_ok()
        );
        assert!(matches!(
            auth.verify_password("wrong"),
            Err(RecoveryAuthError::Invalid)
        ));
    }

    #[test]
    fn sessions_are_signed_expiring_and_tamper_evident() {
        let (_dir, path) = temp_auth();
        let password = generate_password_file(&path).unwrap();
        let auth = RecoveryAuth::new(&path);
        auth.verify_password(&password).unwrap();
        let (token, lifetime) = auth.issue_session().unwrap();
        assert_eq!(lifetime, RECOVERY_SESSION_SECONDS);
        assert!(auth.verify_session(&token).unwrap());
        assert!(!auth.verify_session(&format!("{token}x")).unwrap());
        assert!(!auth.verify_session("v1.0.nonce.signature").unwrap());
        let document = auth.load_document().unwrap();
        let secret = secret_bytes(&document).unwrap();
        let expired = sign_session(&secret, now_seconds().saturating_sub(1)).unwrap();
        assert!(!auth.verify_session(&expired).unwrap());
        let future =
            sign_session(&secret, now_seconds() + RECOVERY_SESSION_SECONDS + 3600).unwrap();
        assert!(!auth.verify_session(&future).unwrap());
    }

    #[test]
    fn repeated_failures_are_throttled_and_success_resets_counter() {
        let (_dir, path) = temp_auth();
        let password = generate_password_file(&path).unwrap();
        let auth = RecoveryAuth::new(&path);
        for _ in 0..MAX_FAILURES - 1 {
            assert!(matches!(
                auth.verify_password("wrong"),
                Err(RecoveryAuthError::Invalid)
            ));
        }
        assert!(matches!(
            auth.verify_password("wrong"),
            Err(RecoveryAuthError::Throttled { retry_after }) if retry_after > 0
        ));
        assert!(matches!(
            auth.verify_password(&password),
            Err(RecoveryAuthError::Throttled { .. })
        ));
        // Simulate the lockout elapsing.
        auth.attempts.lock().unwrap().locked_until = 0;
        assert!(auth.verify_password(&password).is_ok());
        assert_eq!(auth.lockout_status(), None);
    }

    #[test]
    fn missing_or_corrupt_auth_file_reports_not_configured() {
        let (_dir, path) = temp_auth();
        let auth = RecoveryAuth::new(&path);
        assert!(!auth.is_configured());
        assert!(matches!(
            auth.verify_password("anything"),
            Err(RecoveryAuthError::NotConfigured)
        ));
        fs::write(&path, b"{broken").unwrap();
        assert!(!auth.is_configured());
        assert!(matches!(
            auth.verify_session("v1.1.a.b"),
            Err(RecoveryAuthError::Unavailable)
        ));
    }

    #[test]
    fn password_file_rejects_short_or_empty_passwords() {
        let (_dir, path) = temp_auth();
        assert!(write_password_file(&path, "").is_err());
        assert!(write_password_file(&path, "short").is_err());
        assert!(!path.exists());
    }
}
