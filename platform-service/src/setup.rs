//! Local implementation of the first-run web setup.
//!
//! The unprivileged platform service owns the state directory on the data
//! volume, so it can create the first local account, the independent Recovery
//! Environment verifier and the final provisioning marker without touching
//! the read-only system filesystem.

use crate::linux_login::{password_hash, reserved_linux_username};
use crate::{LocalPasswordBlocklist, ServiceError};
use rumahl_account_auth::{
    AccountProvisioningError, LocalAccountAdministrationService, Password, PasswordPolicy,
    PasswordPolicyError,
};
use rumahl_core::{
    AccountStateRepository, LocalAccount, LocalAccountError, UnixTimestamp, UserRole,
};
use rumahl_persistence_sqlite::{
    SqliteAccountRoles, SqliteAccountStateRepository, SqliteLocalAccountAdministrationRepository,
};
use rumahl_platform_web::{
    DeviceSetup, SetupAccessibility, SetupError, SetupOutcome, SetupRequest,
    canonicalize_password, write_password_file,
};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MIN_PASSWORD_CHARS: usize = 15;
const MIN_RECOVERY_PASSWORD_CHARS: usize = 15;
const DEFAULT_BLOCKLIST: &[&str] = &["password", "password123", "123456789", "letmein", "qwerty"];
pub struct LocalDeviceSetup {
    state_dir: PathBuf,
    accounts: PathBuf,
    home_root: PathBuf,
    recovery_auth_file: PathBuf,
    blocklist_path: PathBuf,
    completion: Mutex<()>,
}

impl LocalDeviceSetup {
    pub fn new(
        state_dir: PathBuf,
        accounts: PathBuf,
        home_root: PathBuf,
        recovery_auth_file: PathBuf,
        blocklist_path: PathBuf,
    ) -> Self {
        Self {
            state_dir,
            accounts,
            home_root,
            recovery_auth_file,
            blocklist_path,
            completion: Mutex::new(()),
        }
    }

    fn marker_path(&self) -> PathBuf {
        self.state_dir.join(".provisioned")
    }

    fn blocklist(&self) -> LocalPasswordBlocklist {
        let text = fs::read_to_string(&self.blocklist_path).unwrap_or_default();
        let values: Vec<String> = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect();
        if values.is_empty() {
            LocalPasswordBlocklist(
                DEFAULT_BLOCKLIST
                    .iter()
                    .map(|value| (*value).to_owned())
                    .collect(),
            )
        } else {
            LocalPasswordBlocklist(values.into_iter().collect())
        }
    }

    fn write_private_file(&self, path: &Path, bytes: &[u8]) -> Result<(), ServiceError> {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let temporary = path.with_file_name(format!(
            ".{}.{}.{}.tmp",
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("state"),
            std::process::id(),
            nonce
        ));
        let result = (|| -> std::io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temporary)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            fs::rename(&temporary, path)?;
            if let Ok(directory) = fs::File::open(path.parent().unwrap_or(Path::new("."))) {
                let _ = directory.sync_all();
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result.map_err(Into::into)
    }
}

fn valid_hostname(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 63
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !value.starts_with('-')
        && !value.ends_with('-')
}

fn password_error(error: PasswordPolicyError) -> SetupError {
    match error {
        PasswordPolicyError::TooShort { .. } => {
            SetupError::invalid("password", "password-too-short")
        }
        PasswordPolicyError::TooLong { .. } => SetupError::invalid("password", "password-too-long"),
        PasswordPolicyError::Blocked => SetupError::invalid("password", "password-blocked"),
        PasswordPolicyError::ContainsControlCharacter
        | PasswordPolicyError::MissingCharacterClasses { .. }
        | PasswordPolicyError::InvalidLengthRange
        | PasswordPolicyError::InvalidCharacterClassRequirement => {
            SetupError::invalid("password", "password-invalid")
        }
    }
}

fn default_country(locale: &str) -> &'static str {
    if locale.starts_with("de") { "DE" } else { "US" }
}

fn default_timezone(country: &str) -> &'static str {
    match country {
        "DE" => "Europe/Berlin",
        "AT" => "Europe/Vienna",
        "CH" => "Europe/Zurich",
        "US" => "America/New_York",
        "CA" => "America/Toronto",
        "GB" => "Europe/London",
        "IE" => "Europe/Dublin",
        "FR" => "Europe/Paris",
        "NL" => "Europe/Amsterdam",
        "BE" => "Europe/Brussels",
        "ES" => "Europe/Madrid",
        "PT" => "Europe/Lisbon",
        "IT" => "Europe/Rome",
        "PL" => "Europe/Warsaw",
        "CZ" => "Europe/Prague",
        "SE" => "Europe/Stockholm",
        "NO" => "Europe/Oslo",
        "DK" => "Europe/Copenhagen",
        "FI" => "Europe/Helsinki",
        "TR" => "Europe/Istanbul",
        "AU" => "Australia/Sydney",
        "NZ" => "Pacific/Auckland",
        "JP" => "Asia/Tokyo",
        "KR" => "Asia/Seoul",
        "CN" => "Asia/Shanghai",
        "IN" => "Asia/Kolkata",
        "SG" => "Asia/Singapore",
        "AE" => "Asia/Dubai",
        "BR" => "America/Sao_Paulo",
        "MX" => "America/Mexico_City",
        "ZA" => "Africa/Johannesburg",
        _ => "UTC",
    }
}

fn default_keyboard(locale: &str) -> &'static str {
    if locale.starts_with("de") { "de" } else { "us" }
}

fn validate(
    request: &SetupRequest,
    blocklist: &LocalPasswordBlocklist,
) -> Result<ValidatedSetup, SetupError> {
    let username = request.username.trim().to_ascii_lowercase();
    let display_name = request.display_name.trim().to_owned();
    match LocalAccount::create(&username, &display_name) {
        Ok(_) => {}
        Err(LocalAccountError::InvalidUsername(_)) => {
            return Err(SetupError::invalid("username", "invalid-username"));
        }
        Err(_) => {
            return Err(SetupError::invalid("displayName", "invalid-display-name"));
        }
    }
    if reserved_linux_username(&username) {
        return Err(SetupError::invalid("username", "invalid-username"));
    }
    let hostname = request.hostname.trim().to_ascii_lowercase();
    if !valid_hostname(&hostname) {
        return Err(SetupError::invalid("hostname", "invalid-hostname"));
    }
    if request.password != request.password_confirmation {
        return Err(SetupError::invalid(
            "passwordConfirmation",
            "password-mismatch",
        ));
    }
    let password_chars = request.password.chars().count();
    if password_chars < MIN_PASSWORD_CHARS {
        return Err(SetupError::invalid("password", "password-too-short"));
    }
    if password_chars > 1024 {
        return Err(SetupError::invalid("password", "password-too-long"));
    }
    let prepared = Password::prepare(request.password.clone()).map_err(password_error)?;
    PasswordPolicy::default()
        .validate(&prepared, blocklist)
        .map_err(password_error)?;

    if request.recovery_password != request.recovery_password_confirmation {
        return Err(SetupError::invalid(
            "recoveryPasswordConfirmation",
            "recovery-password-mismatch",
        ));
    }
    let Some(canonical_recovery) = canonicalize_password(&request.recovery_password) else {
        return Err(SetupError::invalid(
            "recoveryPassword",
            "recovery-password-invalid",
        ));
    };
    if canonical_recovery.chars().count() < MIN_RECOVERY_PASSWORD_CHARS {
        return Err(SetupError::invalid(
            "recoveryPassword",
            "recovery-password-too-short",
        ));
    }
    let locale = match request.locale.as_deref() {
        Some("de-DE" | "de") => "de-DE",
        _ => "en-US",
    };
    let country = request
        .country
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_uppercase)
        .unwrap_or_else(|| default_country(locale).to_owned());
    if country.len() != 2 || !country.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return Err(SetupError::invalid("country", "invalid-country"));
    }
    let timezone = request
        .timezone
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| default_timezone(&country))
        .to_owned();
    if timezone.is_empty()
        || timezone.len() > 64
        || !timezone.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'_' | b'+' | b'-')
        })
    {
        return Err(SetupError::invalid("timezone", "invalid-timezone"));
    }
    let keyboard = request
        .keyboard
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| default_keyboard(locale))
        .to_ascii_lowercase();
    if keyboard.is_empty()
        || keyboard.len() > 32
        || !keyboard
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-'))
    {
        return Err(SetupError::invalid("keyboard", "invalid-keyboard"));
    }
    let accessibility = request
        .accessibility
        .clone()
        .unwrap_or_else(SetupAccessibility::default);
    if !(100..=150).contains(&accessibility.text_scale) {
        return Err(SetupError::invalid("accessibility", "invalid-accessibility"));
    }
    Ok(ValidatedSetup {
        username,
        display_name,
        hostname,
        password: request.password.clone(),
        recovery_password: request.recovery_password.clone(),
        locale: locale.to_owned(),
        country,
        timezone,
        keyboard,
        accessibility,
    })
}

struct ValidatedSetup {
    username: String,
    display_name: String,
    hostname: String,
    password: String,
    recovery_password: String,
    locale: String,
    country: String,
    timezone: String,
    keyboard: String,
    accessibility: SetupAccessibility,
}

fn map_provisioning_error(error: AccountProvisioningError<impl std::error::Error>) -> SetupError {
    match error {
        AccountProvisioningError::Account(_) => SetupError::invalid("username", "invalid-username"),
        AccountProvisioningError::Policy(error) => password_error(error),
        AccountProvisioningError::Engine(_) | AccountProvisioningError::Repository(_) => {
            SetupError::Unavailable
        }
    }
}

impl DeviceSetup for LocalDeviceSetup {
    fn required(&self) -> Result<bool, SetupError> {
        if self.marker_path().is_file() {
            return Ok(false);
        }
        // Development seeds and older installations may already contain an
        // account without the marker file. Never put them into setup mode.
        let repository = SqliteAccountStateRepository::open(&self.accounts)
            .map_err(|_| SetupError::Unavailable)?;
        let state = repository.load().map_err(|_| SetupError::Unavailable)?;
        Ok(state.accounts().is_empty())
    }

    fn complete(&self, request: SetupRequest) -> Result<SetupOutcome, SetupError> {
        if !self.required()? {
            return Err(SetupError::AlreadyCompleted);
        }
        let blocklist = self.blocklist();
        let validated = validate(&request, &blocklist)?;
        let _guard = self
            .completion
            .lock()
            .map_err(|_| SetupError::Unavailable)?;
        if !self.required()? {
            return Err(SetupError::AlreadyCompleted);
        }

        let linux_hash = password_hash(&validated.password).map_err(|_| SetupError::Unavailable)?;
        // Recovery verifier, device name and Linux console login record are
        // written first. If account provisioning then fails, setup remains
        // pending and all files are safely replaced on the next attempt.
        write_password_file(&self.recovery_auth_file, &validated.recovery_password)
            .map_err(|_| SetupError::Unavailable)?;
        let _ = fs::set_permissions(&self.recovery_auth_file, fs::Permissions::from_mode(0o640));
        self.write_private_file(
            &self.state_dir.join("hostname"),
            format!("{}\n", validated.hostname).as_bytes(),
        )
        .map_err(|_| SetupError::Unavailable)?;
        self.write_private_file(
            &self.state_dir.join("linux-login.tsv"),
            format!(
                "{}\t{}\t{}\t1\n",
                validated.username, validated.display_name, linux_hash
            )
            .as_bytes(),
        )
        .map_err(|_| SetupError::Unavailable)?;
        let preferences = serde_json::json!({
            "version": 1,
            "country": validated.country,
            "language": if validated.locale.starts_with("de") { "de" } else { "en" },
            "locale": validated.locale,
            "timezone": validated.timezone,
            "keyboard": validated.keyboard,
            "accessibility": {
                "textScale": validated.accessibility.text_scale,
                "strongText": validated.accessibility.strong_text,
                "strongFocus": validated.accessibility.strong_focus,
                "underlineLinks": validated.accessibility.underline_links,
                "reduceMotion": validated.accessibility.reduce_motion,
                "reduceTransparency": validated.accessibility.reduce_transparency,
            }
        });
        self.write_private_file(
            &self.state_dir.join("device-preferences.json"),
            format!("{preferences}\n").as_bytes(),
        )
        .map_err(|_| SetupError::Unavailable)?;

        let account_repository = SqliteAccountStateRepository::open(&self.accounts)
            .map_err(|_| SetupError::Unavailable)?;
        let mut state = account_repository
            .load()
            .map_err(|_| SetupError::Unavailable)?;
        if !state.accounts().is_empty() {
            return Err(SetupError::AlreadyCompleted);
        }
        let administration = LocalAccountAdministrationService::with_password_policy(
            SqliteLocalAccountAdministrationRepository::open(&self.accounts)
                .map_err(|_| SetupError::Unavailable)?,
            blocklist,
            PasswordPolicy::default(),
        );
        let user_id = administration
            .provision_password_account(
                &mut state,
                &validated.username,
                &validated.display_name,
                validated.password.clone(),
                UnixTimestamp::now().map_err(|_| SetupError::Unavailable)?,
            )
            .map_err(map_provisioning_error)?;
        let roles =
            SqliteAccountRoles::open(&self.accounts).map_err(|_| SetupError::Unavailable)?;
        roles
            .set_role(user_id, UserRole::Owner)
            .map_err(|_| SetupError::Unavailable)?;
        let _ = account_repository.save_profile(
            user_id,
            &validated.display_name,
            &validated.locale,
            None,
        );
        crate::user_homes::ensure_user_home(&self.home_root, &validated.username)
            .map_err(|_| SetupError::Unavailable)?;
        self.write_private_file(&self.marker_path(), b"provisioned\n")
            .map_err(|_| SetupError::Unavailable)?;
        // Make the new Linux account usable immediately; no reboot is needed
        // before signing in from the browser or opening the Terminal.
        let _ = rumahl_platform_web::sync_linux_login_accounts();
        Ok(SetupOutcome {
            hostname: validated.hostname,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_request() -> SetupRequest {
        SetupRequest {
            username: "alice".to_owned(),
            display_name: "Alice".to_owned(),
            hostname: "rumahl".to_owned(),
            password: "correct horse battery staple".to_owned(),
            password_confirmation: "correct horse battery staple".to_owned(),
            recovery_password: "ABCD-EFGH-JKLM-NPQR-STUV".to_owned(),
            recovery_password_confirmation: "ABCD-EFGH-JKLM-NPQR-STUV".to_owned(),
            locale: Some("de-DE".to_owned()),
            country: Some("DE".to_owned()),
            timezone: Some("Europe/Berlin".to_owned()),
            keyboard: Some("de".to_owned()),
            accessibility: Some(SetupAccessibility {
                text_scale: 115,
                strong_text: true,
                ..SetupAccessibility::default()
            }),
        }
    }

    fn setup(temp: &tempfile::TempDir) -> LocalDeviceSetup {
        let state = temp.path().join("state");
        fs::create_dir_all(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        LocalDeviceSetup::new(
            state.clone(),
            state.join("accounts.sqlite"),
            temp.path().join("home"),
            state.join("recovery-auth.json"),
            state.join("password-blocklist.txt"),
        )
    }

    #[test]
    fn rejects_invalid_values_before_creating_a_marker() {
        let temp = tempfile::tempdir().unwrap();
        let service = setup(&temp);
        assert!(service.required().unwrap());
        let mut request = valid_request();
        request.password = "short".to_owned();
        request.password_confirmation = "short".to_owned();
        assert_eq!(
            service.complete(request).unwrap_err(),
            SetupError::invalid("password", "password-too-short")
        );
        let mut request = valid_request();
        request.hostname = "-bad".to_owned();
        assert_eq!(
            service.complete(request).unwrap_err(),
            SetupError::invalid("hostname", "invalid-hostname")
        );
        let mut request = valid_request();
        request.recovery_password = "same-password".to_owned();
        request.recovery_password_confirmation = "same-password".to_owned();
        assert_eq!(
            service.complete(request).unwrap_err(),
            SetupError::invalid("recoveryPassword", "recovery-password-too-short")
        );
        assert!(service.required().unwrap());
        assert!(!temp.path().join("state/.provisioned").exists());
    }

    #[test]
    fn completes_setup_once_and_writes_real_state() {
        let temp = tempfile::tempdir().unwrap();
        let service = setup(&temp);
        let outcome = service.complete(valid_request()).unwrap();
        assert_eq!(outcome.hostname, "rumahl");
        assert!(!service.required().unwrap());
        let marker = temp.path().join("state/.provisioned");
        assert!(marker.is_file());
        assert_eq!(
            fs::metadata(&marker).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let auth_path = temp.path().join("state/recovery-auth.json");
        let auth = rumahl_platform_web::RecoveryAuth::new(&auth_path);
        assert!(auth.is_configured());
        assert!(auth.verify_password("abcd efgh jklm npqr stuv").is_ok());
        let hostname = fs::read_to_string(temp.path().join("state/hostname")).unwrap();
        assert_eq!(hostname.trim(), "rumahl");
        let login_file = temp.path().join("state/linux-login.tsv");
        assert_eq!(
            fs::metadata(&login_file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let login = fs::read_to_string(&login_file).unwrap();
        assert!(login.starts_with("alice\tAlice\t$6$"));
        assert!(!login.contains("correct horse battery staple"));
        assert_eq!(login.lines().count(), 1);
        let accounts =
            SqliteAccountStateRepository::open(temp.path().join("state/accounts.sqlite"))
                .unwrap()
                .load()
                .unwrap();
        let account = accounts.accounts().accounts().first().unwrap();
        assert_eq!(account.username().as_str(), "alice");
        let roles = SqliteAccountRoles::open(temp.path().join("state/accounts.sqlite")).unwrap();
        assert_eq!(roles.role(*account.user_id()).unwrap(), UserRole::Owner);
        assert!(temp.path().join("home/alice/Documents").is_dir());
        let region: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(temp.path().join("state/device-preferences.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(region["country"], "DE");
        assert_eq!(region["locale"], "de-DE");
        assert_eq!(region["timezone"], "Europe/Berlin");
        assert_eq!(region["keyboard"], "de");
        assert_eq!(region["accessibility"]["textScale"], 115);
        assert_eq!(region["accessibility"]["strongText"], true);
        assert_eq!(
            fs::metadata(temp.path().join("state/device-preferences.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            service.complete(valid_request()).unwrap_err(),
            SetupError::AlreadyCompleted
        );
    }

    #[test]
    fn reserved_linux_usernames_are_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let service = setup(&temp);
        for username in ["root", "daemon", "rumahl-platform"] {
            let mut request = valid_request();
            request.username = username.to_owned();
            assert_eq!(
                service.complete(request).unwrap_err(),
                SetupError::invalid("username", "invalid-username")
            );
        }
        assert!(service.required().unwrap());
    }

    #[test]
    fn rejects_invalid_region_and_accessibility_choices() {
        let temp = tempfile::tempdir().unwrap();
        let service = setup(&temp);
        let mut request = valid_request();
        request.country = Some("deutschland".to_owned());
        assert_eq!(
            service.complete(request).unwrap_err(),
            SetupError::invalid("country", "invalid-country")
        );
        let mut request = valid_request();
        request.timezone = Some("../etc/passwd".to_owned());
        assert_eq!(
            service.complete(request).unwrap_err(),
            SetupError::invalid("timezone", "invalid-timezone")
        );
        let mut request = valid_request();
        request.keyboard = Some("de layout!".to_owned());
        assert_eq!(
            service.complete(request).unwrap_err(),
            SetupError::invalid("keyboard", "invalid-keyboard")
        );
        let mut request = valid_request();
        request.accessibility = Some(SetupAccessibility {
            text_scale: 500,
            ..SetupAccessibility::default()
        });
        assert_eq!(
            service.complete(request).unwrap_err(),
            SetupError::invalid("accessibility", "invalid-accessibility")
        );
        assert!(service.required().unwrap());
    }

    #[test]
    fn builtin_blocklist_is_effective_when_no_file_exists() {
        let temp = tempfile::tempdir().unwrap();
        let service = setup(&temp);
        let mut request = valid_request();
        request.password = "password-qwerty-12345".to_owned();
        request.password_confirmation = "password-qwerty-12345".to_owned();
        fs::write(
            temp.path().join("state/password-blocklist.txt"),
            "password-qwerty-12345\n",
        )
        .unwrap();
        assert_eq!(
            service.complete(request).unwrap_err(),
            SetupError::invalid("password", "password-blocked")
        );
        fs::remove_file(temp.path().join("state/password-blocklist.txt")).unwrap();
        let mut request = valid_request();
        request.password = "password".to_owned();
        request.password_confirmation = "password".to_owned();
        assert_eq!(
            service.complete(request).unwrap_err(),
            SetupError::invalid("password", "password-too-short")
        );
    }
}
