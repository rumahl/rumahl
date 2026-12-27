//! Bidirectional account awareness between Linux and rumahl OS.
//!
//! rumahl OS owns the account store, but Linux tools such as `passwd` can still
//! change `/etc/shadow` directly. This watcher reads the live Linux account
//! database through the root broker and imports password, display-name and
//! lock-state changes into the persistent rumahl OS account store and the
//! timestamp-safe Linux login TSV, so a Linux password change is immediately
//! the web login password as well.

use crate::linux_login::LinuxLoginStore;
use rumahl_account_auth::{
    PasswordCredentialRecord, PasswordCredentialRepository, PasswordHashRecord,
};
use rumahl_core::{
    AccountStateRepository, AccountStatus, AuditAction, AuditActor, AuditLog, AuditOutcome,
    NewAuditEvent, UnixTimestamp, UserRole,
};
use rumahl_persistence_sqlite::{
    SqliteAccountRoles, SqliteAccountStateRepository, SqlitePasswordCredentialRepository,
};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

fn valid_display(value: &str) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty() && trimmed.chars().count() <= 128 && !trimmed.chars().any(char::is_control)
}

/// Imports Linux account changes into rumahl OS. Returns the number of changed
/// account records. A missing broker is a no-op for development instances.
pub fn sync_from_linux(
    state_dir: &Path,
    accounts_path: &Path,
    home_root: &Path,
    audit: Option<&Arc<dyn AuditLog>>,
) -> Result<usize, String> {
    let Some(linux_accounts) = rumahl_platform_web::read_linux_login_accounts() else {
        return Ok(0);
    };
    sync_accounts_from_linux(state_dir, accounts_path, home_root, linux_accounts, audit)
}

fn sync_accounts_from_linux(
    state_dir: &Path,
    accounts_path: &Path,
    home_root: &Path,
    linux_accounts: Vec<rumahl_platform_web::LinuxAccountState>,
    audit: Option<&Arc<dyn AuditLog>>,
) -> Result<usize, String> {
    let login_store = LinuxLoginStore::new(state_dir.join("linux-login.tsv"));
    let mut tsv = login_store
        .record_map()
        .map_err(|error| error.to_string())?;
    let repository =
        SqliteAccountStateRepository::open(accounts_path).map_err(|error| error.to_string())?;
    let mut state = repository.load().map_err(|error| error.to_string())?;
    let credentials = SqlitePasswordCredentialRepository::open(accounts_path)
        .map_err(|error| error.to_string())?;
    let roles = SqliteAccountRoles::open(accounts_path).map_err(|error| error.to_string())?;
    let now = UnixTimestamp::now().map_err(|error| error.to_string())?;
    let mut changed = 0_usize;
    let mut state_changed = false;
    let mut seen = HashSet::new();
    let mut new_profiles = Vec::new();

    for linux in linux_accounts {
        let username = linux.username.trim().to_ascii_lowercase();
        if username.is_empty() || !seen.insert(username.clone()) {
            continue;
        }
        let display = if valid_display(&linux.display_name) {
            linux.display_name.trim().to_owned()
        } else {
            username.clone()
        };
        let previous_tsv = tsv.get(&username).cloned();
        let linux_password_changed = match &previous_tsv {
            Some(record) => linux
                .password_hash
                .as_deref()
                .is_some_and(|hash| hash != record.password_hash),
            None => true,
        };
        let existing = state
            .accounts()
            .accounts()
            .iter()
            .find(|account| account.username().as_str() == username)
            .map(|account| {
                (
                    *account.user_id(),
                    account.display_name().to_owned(),
                    account.status(),
                )
            });
        let user_id = if let Some((user_id, current_display, status)) = existing {
            if current_display != display {
                state
                    .update_account_profile(&user_id, &username, &display)
                    .map_err(|error| error.to_string())?;
                state_changed = true;
                changed += 1;
            }
            if linux.active {
                match status {
                    AccountStatus::Active => {}
                    AccountStatus::Locked => {
                        state
                            .unlock_account(&user_id)
                            .map_err(|error| error.to_string())?;
                        state_changed = true;
                        changed += 1;
                    }
                    AccountStatus::Disabled => {
                        state
                            .enable_account(&user_id)
                            .map_err(|error| error.to_string())?;
                        state_changed = true;
                        changed += 1;
                    }
                }
            } else if status == AccountStatus::Active {
                state
                    .disable_account(&user_id, now)
                    .map_err(|error| error.to_string())?;
                state_changed = true;
                changed += 1;
            }
            user_id
        } else {
            let user_id = state
                .create_account(&username, &display)
                .map_err(|error| error.to_string())?;
            let _ = roles.set_role(user_id, UserRole::User);
            crate::user_homes::ensure_user_home(home_root, &username).ok();
            if !linux.active {
                state
                    .disable_account(&user_id, now)
                    .map_err(|error| error.to_string())?;
            }
            new_profiles.push((user_id, display.clone(), linux.active));
            state_changed = true;
            changed += 1;
            user_id
        };

        if linux_password_changed
            && let Some(hash) = linux.password_hash.as_deref()
            && let Ok(record) = PasswordHashRecord::parse(hash.to_owned())
        {
            let current = credentials
                .stored_hash(&user_id)
                .map_err(|error| error.to_string())?;
            if current.as_deref() != Some(record.as_str()) {
                credentials
                    .replace(&PasswordCredentialRecord::new(user_id, record, now))
                    .map_err(|error| error.to_string())?;
                changed += 1;
            }
        }

        let tsv_hash = linux
            .password_hash
            .clone()
            .or_else(|| {
                previous_tsv
                    .as_ref()
                    .map(|record| record.password_hash.clone())
            })
            .unwrap_or_default();
        let needs_tsv = match &previous_tsv {
            Some(record) => {
                record.display_name != display
                    || record.active != linux.active
                    || record.password_hash != tsv_hash
            }
            None => true,
        };
        if needs_tsv && tsv_hash.starts_with("$6$") {
            login_store
                .upsert_hash(&username, &display, &tsv_hash, linux.active)
                .map_err(|error| error.to_string())?;
            if let Some(record) = tsv.get_mut(&username) {
                record.display_name = display.clone();
                record.active = linux.active;
                record.password_hash = tsv_hash;
            }
        }
    }

    if state_changed {
        repository
            .store(&state)
            .map_err(|error| error.to_string())?;
        for (user_id, display, active) in new_profiles {
            if active {
                let _ = repository.save_profile(user_id, &display, "en-US", None);
            }
        }
    }
    if changed > 0 {
        // A newly imported Linux account gets its rumahl home created by the
        // unprivileged platform service. Re-run the root helper so ownership
        // and the shared home ACL match the Linux account immediately, not
        // only after the next reboot.
        let _ = rumahl_platform_web::sync_linux_login_accounts();
    }
    if changed > 0
        && let Some(log) = audit
        && let Ok(event) = NewAuditEvent::new(
            now,
            AuditActor::Os,
            AuditAction::Maintenance,
            AuditOutcome::Success,
        )
        .with_target("linux-account-sync")
    {
        let _ = log.record(event);
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LocalPasswordBlocklist, provision};
    use rumahl_account_auth::SessionToken;
    use rumahl_persistence_sqlite::SqlitePasswordCredentialRepository;

    fn hash(password: &str) -> String {
        let mut child = std::process::Command::new("/usr/bin/openssl")
            .args(["passwd", "-6", "-stdin"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(format!("{password}\n").as_bytes())
            .unwrap();
        String::from_utf8(child.wait_with_output().unwrap().stdout)
            .unwrap()
            .trim()
            .to_owned()
    }

    #[test]
    fn imports_a_linux_password_change_into_rumahl_and_the_tsv() {
        let temp = tempfile::tempdir().unwrap();
        let state = temp.path().join("state");
        std::fs::create_dir_all(&state).unwrap();
        let accounts = state.join("accounts.sqlite");
        provision(
            &accounts,
            "alice",
            "Alice",
            SessionToken::generate().unwrap().encode().to_string(),
            LocalPasswordBlocklist::default(),
        )
        .unwrap();
        let old_hash = hash("old long password value");
        let new_hash = hash("new long password value");
        LinuxLoginStore::new(state.join("linux-login.tsv"))
            .upsert_hash("alice", "Alice", &old_hash, true)
            .unwrap();
        let changed = sync_accounts_from_linux(
            &state,
            &accounts,
            &temp.path().join("home"),
            vec![rumahl_platform_web::LinuxAccountState {
                username: "alice".into(),
                display_name: "Alice".into(),
                password_hash: Some(new_hash.clone()),
                active: true,
            }],
            None,
        )
        .unwrap();
        assert!(changed >= 1);
        let repository = SqliteAccountStateRepository::open(&accounts).unwrap();
        let state_value = repository.load().unwrap();
        let user = state_value
            .accounts()
            .accounts()
            .iter()
            .find(|account| account.username().as_str() == "alice")
            .unwrap();
        let credentials = SqlitePasswordCredentialRepository::open(&accounts).unwrap();
        assert_eq!(
            credentials.stored_hash(user.user_id()).unwrap().as_deref(),
            Some(new_hash.as_str())
        );
        let tsv = LinuxLoginStore::new(state.join("linux-login.tsv"))
            .record_map()
            .unwrap();
        assert_eq!(tsv["alice"].password_hash, new_hash);
        // A second pass is idempotent.
        let repeated = sync_accounts_from_linux(
            &state,
            &accounts,
            &temp.path().join("home"),
            vec![rumahl_platform_web::LinuxAccountState {
                username: "alice".into(),
                display_name: "Alice".into(),
                password_hash: Some(new_hash),
                active: true,
            }],
            None,
        )
        .unwrap();
        assert_eq!(repeated, 0);
    }
}
