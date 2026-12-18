use std::error::Error;
use std::fmt;
use std::io::Write as _;
use std::process::{Command, Stdio};

use argon2::password_hash::{
    Error as PasswordHashingError, PasswordHasher, PasswordVerifier, phc::PasswordHash,
};
use argon2::{Algorithm, Argon2, Params, Version};
use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

const DEFAULT_MINIMUM_CHARACTERS: usize = 15;
const DEFAULT_MAXIMUM_CHARACTERS: usize = 1_024;

pub struct Password(Zeroizing<String>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasswordPolicy {
    minimum_characters: usize,
    maximum_characters: usize,
    required_character_classes: u32,
}

pub trait PasswordBlocklist {
    fn contains(&self, normalized_password: &str) -> bool;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasswordPolicyError {
    TooShort { minimum: usize },
    TooLong { maximum: usize },
    MissingCharacterClasses { required: u32 },
    ContainsControlCharacter,
    Blocked,
    InvalidLengthRange,
    InvalidCharacterClassRequirement,
}

#[derive(Clone, PartialEq, Eq)]
pub struct PasswordHashRecord(String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasswordHashRecordError {
    InvalidPhcString,
    UnsupportedAlgorithm,
    UnsupportedVersion,
    InvalidParameters,
    ParametersTooWeak,
    MissingSalt,
    MissingHash,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Argon2idPasswordEngine;

#[derive(Debug)]
pub enum PasswordEngineError {
    Hashing(PasswordHashingError),
    InvalidStoredHash(PasswordHashRecordError),
    VerifierUnavailable,
}

impl Password {
    pub fn prepare(candidate: String) -> Result<Self, PasswordPolicyError> {
        let normalized = candidate.nfc().collect::<String>();

        if normalized.chars().count() > DEFAULT_MAXIMUM_CHARACTERS {
            return Err(PasswordPolicyError::TooLong {
                maximum: DEFAULT_MAXIMUM_CHARACTERS,
            });
        }

        if normalized.chars().any(char::is_control) {
            return Err(PasswordPolicyError::ContainsControlCharacter);
        }

        Ok(Self(Zeroizing::new(normalized)))
    }

    fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Password").finish_non_exhaustive()
    }
}

impl PasswordPolicy {
    pub fn new(
        minimum_characters: usize,
        maximum_characters: usize,
    ) -> Result<Self, PasswordPolicyError> {
        Self::with_character_classes(minimum_characters, maximum_characters, 0)
    }

    /// A policy that additionally requires `required_character_classes` of
    /// the four classes (lowercase, uppercase, digits, other symbols).
    pub fn with_character_classes(
        minimum_characters: usize,
        maximum_characters: usize,
        required_character_classes: u32,
    ) -> Result<Self, PasswordPolicyError> {
        if minimum_characters == 0
            || maximum_characters < minimum_characters
            || maximum_characters > DEFAULT_MAXIMUM_CHARACTERS
        {
            return Err(PasswordPolicyError::InvalidLengthRange);
        }
        if required_character_classes > 4 {
            return Err(PasswordPolicyError::InvalidCharacterClassRequirement);
        }

        Ok(Self {
            minimum_characters,
            maximum_characters,
            required_character_classes,
        })
    }

    /// How many of the four character classes the password must use.
    pub fn required_character_classes(&self) -> u32 {
        self.required_character_classes
    }

    pub fn validate<B>(&self, password: &Password, blocklist: &B) -> Result<(), PasswordPolicyError>
    where
        B: PasswordBlocklist,
    {
        let character_count = password.expose().chars().count();

        if character_count < self.minimum_characters {
            return Err(PasswordPolicyError::TooShort {
                minimum: self.minimum_characters,
            });
        }

        if character_count > self.maximum_characters {
            return Err(PasswordPolicyError::TooLong {
                maximum: self.maximum_characters,
            });
        }

        let classes = [
            password.expose().chars().any(|c| c.is_lowercase()),
            password.expose().chars().any(|c| c.is_uppercase()),
            password.expose().chars().any(|c| c.is_ascii_digit()),
            password.expose().chars().any(|c| !c.is_alphanumeric()),
        ]
        .iter()
        .filter(|present| **present)
        .count() as u32;
        if classes < self.required_character_classes {
            return Err(PasswordPolicyError::MissingCharacterClasses {
                required: self.required_character_classes,
            });
        }

        if blocklist.contains(password.expose()) {
            return Err(PasswordPolicyError::Blocked);
        }

        Ok(())
    }

    pub fn minimum_characters(self) -> usize {
        self.minimum_characters
    }

    pub fn maximum_characters(self) -> usize {
        self.maximum_characters
    }
}

impl Default for PasswordPolicy {
    fn default() -> Self {
        Self {
            minimum_characters: DEFAULT_MINIMUM_CHARACTERS,
            maximum_characters: DEFAULT_MAXIMUM_CHARACTERS,
            required_character_classes: 0,
        }
    }
}

fn valid_sha512_crypt(encoded: &str) -> bool {
    let Some(rest) = encoded.strip_prefix("$6$") else {
        return false;
    };
    let Some((salt, hash)) = rest.split_once('$') else {
        return false;
    };
    !salt.is_empty()
        && salt.len() <= 16
        && salt
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'/'))
        && hash.len() == 86
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'/'))
}

impl PasswordHashRecord {
    pub fn parse(encoded: String) -> Result<Self, PasswordHashRecordError> {
        if encoded.starts_with("$6$") {
            return valid_sha512_crypt(&encoded)
                .then_some(Self(encoded))
                .ok_or(PasswordHashRecordError::InvalidPhcString);
        }
        let parsed =
            PasswordHash::new(&encoded).map_err(|_| PasswordHashRecordError::InvalidPhcString)?;

        if parsed.algorithm.as_str() != "argon2id" {
            return Err(PasswordHashRecordError::UnsupportedAlgorithm);
        }

        if parsed.version != Some(Version::V0x13.into()) {
            return Err(PasswordHashRecordError::UnsupportedVersion);
        }

        let parameters =
            Params::try_from(&parsed).map_err(|_| PasswordHashRecordError::InvalidParameters)?;

        if parameters.m_cost() < Params::DEFAULT_M_COST
            || parameters.t_cost() < Params::DEFAULT_T_COST
            || parameters.p_cost() < Params::DEFAULT_P_COST
            || parameters.output_len().unwrap_or_default() < Params::DEFAULT_OUTPUT_LEN
        {
            return Err(PasswordHashRecordError::ParametersTooWeak);
        }

        if parsed.salt.is_none() {
            return Err(PasswordHashRecordError::MissingSalt);
        }

        if parsed.hash.is_none() {
            return Err(PasswordHashRecordError::MissingHash);
        }

        Ok(Self(encoded))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PasswordHashRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasswordHashRecord").finish_non_exhaustive()
    }
}

impl Argon2idPasswordEngine {
    pub fn new() -> Self {
        Self
    }

    pub fn hash(&self, password: &Password) -> Result<PasswordHashRecord, PasswordEngineError> {
        let encoded = self
            .engine()
            .hash_password(password.expose().as_bytes())
            .map_err(PasswordEngineError::Hashing)?
            .to_string();

        PasswordHashRecord::parse(encoded).map_err(PasswordEngineError::InvalidStoredHash)
    }

    pub fn verify(
        &self,
        password: &Password,
        record: &PasswordHashRecord,
    ) -> Result<bool, PasswordEngineError> {
        if record.as_str().starts_with("$6$") {
            return verify_sha512_crypt(password, record.as_str());
        }
        let parsed = PasswordHash::new(record.as_str()).map_err(|_| {
            PasswordEngineError::InvalidStoredHash(PasswordHashRecordError::InvalidPhcString)
        })?;

        match self
            .engine()
            .verify_password(password.expose().as_bytes(), &parsed)
        {
            Ok(()) => Ok(true),
            Err(PasswordHashingError::PasswordInvalid) => Ok(false),
            Err(error) => Err(PasswordEngineError::Hashing(error)),
        }
    }

    fn engine(&self) -> Argon2<'static> {
        Argon2::new(Algorithm::Argon2id, Version::V0x13, Params::DEFAULT)
    }
}

fn verify_sha512_crypt(
    password: &Password,
    encoded: &str,
) -> Result<bool, PasswordEngineError> {
    let Some(rest) = encoded.strip_prefix("$6$") else {
        return Ok(false);
    };
    let Some((salt, _hash)) = rest.split_once('$') else {
        return Ok(false);
    };
    if salt.is_empty() || salt.len() > 16 {
        return Ok(false);
    }
    let mut child = Command::new("/usr/bin/openssl")
        .args(["passwd", "-6", "-salt", salt, "-stdin"])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| PasswordEngineError::VerifierUnavailable)?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(password.expose().as_bytes())
            .and_then(|()| stdin.write_all(b"\n"))
            .map_err(|_| PasswordEngineError::VerifierUnavailable)?;
    }
    let output = child
        .wait_with_output()
        .map_err(|_| PasswordEngineError::VerifierUnavailable)?;
    if !output.status.success() {
        return Err(PasswordEngineError::VerifierUnavailable);
    }
    let computed = String::from_utf8(output.stdout)
        .map_err(|_| PasswordEngineError::VerifierUnavailable)?;
    let computed = computed.trim();
    let left = computed.as_bytes();
    let right = encoded.as_bytes();
    let mut difference = left.len() ^ right.len();
    let length = left.len().max(right.len());
    for index in 0..length {
        difference |= usize::from(
            left.get(index).copied().unwrap_or(0) ^ right.get(index).copied().unwrap_or(0),
        );
    }
    Ok(difference == 0)
}

impl fmt::Display for PasswordPolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooShort { minimum } => {
                write!(f, "password must contain at least {minimum} characters")
            }
            Self::TooLong { maximum } => {
                write!(f, "password must contain at most {maximum} characters")
            }
            Self::MissingCharacterClasses { required } => {
                write!(
                    f,
                    "password must use at least {required} different character classes"
                )
            }
            Self::ContainsControlCharacter => {
                write!(f, "password must not contain control characters")
            }
            Self::Blocked => write!(f, "password appears in the configured blocklist"),
            Self::InvalidLengthRange => write!(f, "password policy length range is invalid"),
            Self::InvalidCharacterClassRequirement => {
                write!(f, "character class requirement must be between 0 and 4")
            }
        }
    }
}

impl Error for PasswordPolicyError {}

impl fmt::Display for PasswordHashRecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPhcString => write!(f, "password verifier is not a valid PHC string"),
            Self::UnsupportedAlgorithm => {
                write!(f, "password verifier does not use Argon2id")
            }
            Self::UnsupportedVersion => {
                write!(f, "password verifier uses an unsupported Argon2 version")
            }
            Self::InvalidParameters => write!(f, "password verifier parameters are invalid"),
            Self::ParametersTooWeak => {
                write!(
                    f,
                    "password verifier parameters are below the security policy"
                )
            }
            Self::MissingSalt => write!(f, "password verifier does not contain a salt"),
            Self::MissingHash => write!(f, "password verifier does not contain a hash"),
        }
    }
}

impl Error for PasswordHashRecordError {}

impl fmt::Display for PasswordEngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hashing(_) => write!(f, "Argon2id password operation failed"),
            Self::VerifierUnavailable => write!(f, "SHA-512 password verifier is unavailable"),
            Self::InvalidStoredHash(_) => write!(f, "stored password verifier is invalid"),
        }
    }
}

impl Error for PasswordEngineError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Hashing(error) => Some(error),
            Self::InvalidStoredHash(error) => Some(error),
            Self::VerifierUnavailable => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestBlocklist;

    impl PasswordBlocklist for TestBlocklist {
        fn contains(&self, normalized_password: &str) -> bool {
            normalized_password == "this password is blocked"
        }
    }

    #[test]
    fn default_policy_accepts_long_unicode_passphrase_without_composition_rules() {
        let password = Password::prepare("ein langes sicheres passwort 🏠".to_owned()).unwrap();

        assert!(
            PasswordPolicy::default()
                .validate(&password, &TestBlocklist)
                .is_ok()
        );
    }

    #[test]
    fn normalizes_unicode_before_hashing() {
        let composed = Password::prepare("12345678901234é".to_owned()).unwrap();
        let decomposed = Password::prepare("12345678901234e\u{301}".to_owned()).unwrap();
        let engine = Argon2idPasswordEngine::new();
        let hash = engine.hash(&composed).unwrap();

        assert!(engine.verify(&decomposed, &hash).unwrap());
    }

    #[test]
    fn policy_rejects_short_and_blocked_passwords() {
        let short = Password::prepare("too short".to_owned()).unwrap();
        let blocked = Password::prepare("this password is blocked".to_owned()).unwrap();
        let policy = PasswordPolicy::default();

        assert!(matches!(
            policy.validate(&short, &TestBlocklist),
            Err(PasswordPolicyError::TooShort { minimum: 15 })
        ));
        assert_eq!(
            policy.validate(&blocked, &TestBlocklist),
            Err(PasswordPolicyError::Blocked)
        );
    }

    #[test]
    fn hashes_with_argon2id_and_unique_salts() {
        let password = Password::prepare("correct horse battery staple".to_owned()).unwrap();
        let engine = Argon2idPasswordEngine::new();
        let first = engine.hash(&password).unwrap();
        let second = engine.hash(&password).unwrap();

        assert!(
            first
                .as_str()
                .starts_with("$argon2id$v=19$m=19456,t=2,p=1$")
        );
        assert_ne!(first.as_str(), second.as_str());
        assert!(engine.verify(&password, &first).unwrap());
    }

    #[test]
    fn verifies_linux_sha512_crypt_verifiers() {
        let password = Password::prepare("correct horse battery staple".to_owned()).unwrap();
        let record = PasswordHashRecord::parse(
            "$6$testsalt$9tU5NQYcLeuboDag230loFJanksj75jFIlucSo9r47CyTiNMgjx5cylpNvPe97bG2u8Bq2FzQ/lxF6iIPXKB90"
                .to_owned(),
        )
        .unwrap();
        let engine = Argon2idPasswordEngine::new();
        assert!(engine.verify(&password, &record).unwrap());
        let wrong = Password::prepare("another long password".to_owned()).unwrap();
        assert!(!engine.verify(&wrong, &record).unwrap());
    }

    #[test]
    fn debug_output_does_not_expose_password_or_hash() {
        let password = Password::prepare("correct horse battery staple".to_owned()).unwrap();
        let hash = Argon2idPasswordEngine::new().hash(&password).unwrap();

        assert_eq!(format!("{password:?}"), "Password { .. }");
        assert_eq!(format!("{hash:?}"), "PasswordHashRecord { .. }");
    }

    #[test]
    fn rejects_argon2id_verifier_below_policy_parameters() {
        let password = Password::prepare("correct horse battery staple".to_owned()).unwrap();
        let weak_engine = Argon2::new(
            Algorithm::Argon2id,
            Version::V0x13,
            Params::new(4_096, 1, 1, Some(16)).unwrap(),
        );
        let weak_hash = weak_engine
            .hash_password(password.expose().as_bytes())
            .unwrap()
            .to_string();

        assert_eq!(
            PasswordHashRecord::parse(weak_hash).unwrap_err(),
            PasswordHashRecordError::ParametersTooWeak
        );
    }
}

#[cfg(test)]
mod class_tests {
    use super::*;

    fn policy(required: u32) -> PasswordPolicy {
        PasswordPolicy::with_character_classes(8, 128, required).unwrap()
    }

    fn blocklist() -> impl PasswordBlocklist {
        struct None;
        impl PasswordBlocklist for None {
            fn contains(&self, _: &str) -> bool {
                false
            }
        }
        None
    }

    #[test]
    fn required_classes_are_enforced() {
        let list = blocklist();
        assert_eq!(policy(0).required_character_classes(), 0);
        assert!(PasswordPolicy::with_character_classes(8, 128, 5).is_err());

        // One class is not two.
        let one = Password::prepare("onlylowercase".to_owned()).unwrap();
        assert!(matches!(
            policy(2).validate(&one, &list),
            Err(PasswordPolicyError::MissingCharacterClasses { required: 2 })
        ));
        // Two classes satisfy two.
        let two = Password::prepare("lowercase123".to_owned()).unwrap();
        assert!(policy(2).validate(&two, &list).is_ok());
        // Four classes satisfy four.
        let four = Password::prepare("Lowercase123!".to_owned()).unwrap();
        assert!(policy(4).validate(&four, &list).is_ok());
        assert!(matches!(
            policy(4).validate(&two, &list),
            Err(PasswordPolicyError::MissingCharacterClasses { required: 4 })
        ));
        // Zero keeps today's behavior: length and blocklist only.
        assert!(policy(0).validate(&one, &list).is_ok());
    }
}
