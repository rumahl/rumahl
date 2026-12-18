//! Persistent account and session administration for the local service.
use std::sync::Arc;

use rumahl_account_auth::LocalAccountAdministrationService;
use rumahl_account_auth::PasswordPolicy;
use rumahl_core::{
    AccountSession, AccountStateRepository, AccountStatus, AuditLog, AuditQuery, PolicyKey,
    UnixTimestamp, UserId, UserRole,
};
use rumahl_persistence_sqlite::{
    BrowserSessionError, PolicyStoreError, SessionClientRecord, SqliteAccountRoles,
    SqliteAccountStateRepository, SqliteBrowserSessionRepository,
    SqliteLocalAccountAdministrationRepository, SqlitePolicyStore,
};
use rumahl_platform_web::{
    AdminAuditEntry, AdminError, AdminGroup, AdminPolicyAssignment, AdminSession, AdminUser,
    Administration,
};
use rumahl_ui_contracts::ShellUserRole;
use std::path::{Path, PathBuf};

use crate::linux_login::{LinuxLoginStore, password_hash, reserved_linux_username};
use crate::{LocalPasswordBlocklist, ServiceError, shell_role};

type PasswordAdministration = LocalAccountAdministrationService<
    SqliteLocalAccountAdministrationRepository,
    LocalPasswordBlocklist,
>;

pub struct LocalAdministration {
    path: std::path::PathBuf,
    accounts: SqliteAccountStateRepository,
    roles: SqliteAccountRoles,
    sessions: SqliteBrowserSessionRepository,
    audit: Option<Arc<dyn AuditLog>>,
    policies: SqlitePolicyStore,
    /// Home root for new accounts; `None` leaves home creation to the
    /// deployment.
    home_root: Option<std::path::PathBuf>,
    /// TSV store consumed by the root boot helper for Linux console logins.
    linux_login_file: Option<PathBuf>,
}

impl LocalAdministration {
    pub fn open(path: &Path, audit: Option<Arc<dyn AuditLog>>) -> Result<Self, ServiceError> {
        let roles = SqliteAccountRoles::open(path)?;
        roles.ensure_owner()?;
        Ok(Self {
            path: path.to_path_buf(),
            accounts: SqliteAccountStateRepository::open(path)?,
            roles,
            sessions: SqliteBrowserSessionRepository::open(path)?,
            audit,
            policies: SqlitePolicyStore::open(path)?,
            home_root: None,
            linux_login_file: None,
        })
    }

    /// Creates `/user/<username>` with the standard directories for every new
    /// account. Best effort: an account whose home cannot be created stays
    /// usable, and the home area reports absent.
    pub fn with_home_root(mut self, home_root: impl Into<std::path::PathBuf>) -> Self {
        self.home_root = Some(home_root.into());
        self
    }

    /// Enables synchronisation of Linux console-login records into the
    /// platform-owned TSV consumed at the next boot.
    pub fn with_linux_login_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.linux_login_file = Some(path.into());
        self
    }

    fn require_admin(&self, actor: UserId) -> Result<(), AdminError> {
        if self
            .roles
            .role(actor)
            .map_err(|_| AdminError::Unavailable)?
            .is_administrator()
        {
            Ok(())
        } else {
            Err(AdminError::Forbidden)
        }
    }

    fn admin_user(&self, account: &rumahl_core::LocalAccount, role: UserRole) -> AdminUser {
        AdminUser {
            id: account.user_id().to_string(),
            username: account.username().as_str().to_owned(),
            display_name: account.display_name().to_owned(),
            status: status_name(account.status()).to_owned(),
            role: shell_role(role),
        }
    }

    /// The account administration bound to the device password policy, so a
    /// stricter rule applies to the very next create or reset. Building this
    /// is a field assignment, not a hash, so it is done per call.
    fn passwords(&self) -> Result<PasswordAdministration, AdminError> {
        let read = |key: &str| -> u64 {
            self.policies
                .effective_device(&PolicyKey::parse(key).expect("catalog key"))
                .ok()
                .and_then(|value| value.as_number())
                .unwrap_or(0)
        };
        let minimum_characters = read("rumahl.password.min_length").max(6);
        let required_character_classes = read("rumahl.password.require_classes").min(4);
        let policy = PasswordPolicy::with_character_classes(
            minimum_characters.min(usize::MAX as u64) as usize,
            1024,
            required_character_classes as u32,
        )
        .map_err(|_| AdminError::Unavailable)?;
        let repository = SqliteLocalAccountAdministrationRepository::open(&self.path)
            .map_err(|_| AdminError::Unavailable)?;
        Ok(LocalAccountAdministrationService::with_password_policy(
            repository,
            LocalPasswordBlocklist::default(),
            policy,
        ))
    }

    fn administrator_count(&self, state: &rumahl_core::AccountState) -> Result<usize, AdminError> {
        let roles = self.roles.roles().map_err(|_| AdminError::Unavailable)?;
        let mut count = 0;
        for (user_id, role) in roles {
            if role.is_administrator()
                && state
                    .accounts()
                    .get(&user_id)
                    .is_some_and(rumahl_core::LocalAccount::can_authenticate)
            {
                count += 1;
            }
        }
        Ok(count)
    }

    fn sync_linux_login(&self) {
        if self.linux_login_file.is_some() {
            let _ = rumahl_platform_web::sync_linux_login_accounts();
        }
    }
}

impl Administration for LocalAdministration {
    fn role(&self, user_id: UserId) -> Result<UserRole, AdminError> {
        self.roles
            .role(user_id)
            .map_err(|_| AdminError::Unavailable)
    }

    fn list_users(&self, actor: UserId) -> Result<Vec<AdminUser>, AdminError> {
        self.require_admin(actor)?;
        let state = self.accounts.load().map_err(|_| AdminError::Unavailable)?;
        let roles = self.roles.roles().map_err(|_| AdminError::Unavailable)?;
        let mut users = state
            .accounts()
            .accounts()
            .iter()
            .map(|account| {
                let role = roles
                    .iter()
                    .find(|(user_id, _)| user_id == account.user_id())
                    .map_or(UserRole::User, |(_, role)| *role);
                self.admin_user(account, role)
            })
            .collect::<Vec<_>>();
        users.sort_by(|left, right| left.username.cmp(&right.username));
        Ok(users)
    }

    fn create_user(
        &self,
        actor: UserId,
        username: &str,
        display_name: &str,
        password: String,
        role: ShellUserRole,
    ) -> Result<AdminUser, AdminError> {
        self.require_admin(actor)?;
        if role == ShellUserRole::Owner {
            return Err(AdminError::Invalid);
        }
        let normalized_username = username.trim().to_ascii_lowercase();
        if reserved_linux_username(&normalized_username) {
            return Err(AdminError::Invalid);
        }
        let linux_hash = if self.linux_login_file.is_some() {
            Some(password_hash(&password).map_err(|_| AdminError::Unavailable)?)
        } else {
            None
        };
        let mut state = self.accounts.load().map_err(|_| AdminError::Unavailable)?;
        let user_id = self
            .passwords()?
            .provision_password_account(
                &mut state,
                username,
                display_name,
                password,
                UnixTimestamp::now().map_err(|_| AdminError::Unavailable)?,
            )
            .map_err(|_| AdminError::Invalid)?;
        let core_role = core_role(role);
        self.roles
            .set_role(user_id, core_role)
            .map_err(|_| AdminError::Unavailable)?;
        let account = state
            .accounts()
            .get(&user_id)
            .ok_or(AdminError::Unavailable)?;
        if let Some(home_root) = self.home_root.as_deref() {
            let _ = crate::user_homes::ensure_user_home(home_root, account.username().as_str());
        }
        if let (Some(path), Some(hash)) = (&self.linux_login_file, linux_hash) {
            LinuxLoginStore::new(path)
                .upsert_hash(
                    account.username().as_str(),
                    account.display_name(),
                    &hash,
                    true,
                )
                .map_err(|_| AdminError::Unavailable)?;
        }
        self.sync_linux_login();
        Ok(self.admin_user(account, core_role))
    }

    fn update_user(
        &self,
        actor: UserId,
        user_id: UserId,
        status: Option<String>,
        role: Option<ShellUserRole>,
        username: Option<String>,
        display_name: Option<String>,
    ) -> Result<AdminUser, AdminError> {
        self.require_admin(actor)?;
        let mut state = self.accounts.load().map_err(|_| AdminError::Unavailable)?;
        let current = state.accounts().get(&user_id).ok_or(AdminError::NotFound)?;
        let current_role = self
            .roles
            .role(user_id)
            .map_err(|_| AdminError::Unavailable)?;
        let current_status = current.status();
        let current_username = current.username().as_str().to_owned();
        let current_display_name = current.display_name().to_owned();
        let next_role = role.map(core_role).unwrap_or(current_role);
        if (next_role == UserRole::Owner) != (current_role == UserRole::Owner) {
            return Err(AdminError::Conflict);
        }
        let next_username = username.unwrap_or_else(|| current_username.clone());
        let next_display_name = display_name.unwrap_or_else(|| current_display_name.clone());
        let profile_changed =
            next_username != current_username || next_display_name != current_display_name;
        if next_username.trim().to_ascii_lowercase() != current_username
            && reserved_linux_username(&next_username.trim().to_ascii_lowercase())
        {
            return Err(AdminError::Invalid);
        }
        if profile_changed {
            if state.accounts().accounts().iter().any(|account| {
                account.user_id() != &user_id
                    && account
                        .username()
                        .as_str()
                        .eq_ignore_ascii_case(next_username.trim())
            }) {
                return Err(AdminError::Conflict);
            }
            state
                .update_account_profile(&user_id, &next_username, &next_display_name)
                .map_err(|_| AdminError::Invalid)?;
        }
        let next_status = status
            .as_deref()
            .map(parse_status)
            .transpose()?
            .unwrap_or(current_status);

        if user_id == actor
            && (next_status != AccountStatus::Active || !next_role.is_administrator())
        {
            return Err(AdminError::Conflict);
        }
        if current_role.is_administrator()
            && !next_role.is_administrator()
            && self.administrator_count(&state)? <= 1
        {
            return Err(AdminError::Conflict);
        }

        let now = UnixTimestamp::now().map_err(|_| AdminError::Unavailable)?;
        match next_status {
            AccountStatus::Active => match current_status {
                AccountStatus::Active => {}
                AccountStatus::Locked => state
                    .unlock_account(&user_id)
                    .map_err(|_| AdminError::Conflict)?,
                AccountStatus::Disabled => state
                    .enable_account(&user_id)
                    .map_err(|_| AdminError::Conflict)?,
            },
            AccountStatus::Locked => {
                state
                    .lock_account(&user_id, now)
                    .map_err(|_| AdminError::Conflict)?;
            }
            AccountStatus::Disabled => {
                state
                    .disable_account(&user_id, now)
                    .map_err(|_| AdminError::Conflict)?;
            }
        }
        if next_status != current_status || profile_changed {
            self.accounts
                .store(&state)
                .map_err(|_| AdminError::Unavailable)?;
        }
        if next_username.trim().to_ascii_lowercase() != current_username {
            if let Some(home_root) = self.home_root.as_deref() {
                let next_name = next_username.trim().to_ascii_lowercase();
                let old_home = home_root.join(&current_username);
                let new_home = home_root.join(&next_name);
                if old_home.is_dir()
                    && !std::fs::symlink_metadata(&old_home)
                        .map(|meta| meta.file_type().is_symlink())
                        .unwrap_or(true)
                    && !new_home.exists()
                {
                    let _ = std::fs::rename(&old_home, &new_home);
                }
                if !new_home.exists() {
                    let _ = crate::user_homes::ensure_user_home(home_root, &next_name);
                }
            }
        }
        if next_role != current_role {
            self.roles
                .set_role(user_id, next_role)
                .map_err(|_| AdminError::Unavailable)?;
        }
        let account = state
            .accounts()
            .get(&user_id)
            .ok_or(AdminError::Unavailable)?;
        if let Some(path) = &self.linux_login_file {
            LinuxLoginStore::new(path)
                .update_identity(
                    &current_username,
                    account.username().as_str(),
                    account.display_name(),
                    account.status() == AccountStatus::Active,
                )
                .map_err(|_| AdminError::Unavailable)?;
        }
        self.sync_linux_login();
        Ok(self.admin_user(account, next_role))
    }

    fn delete_user(&self, actor: UserId, user_id: UserId) -> Result<(), AdminError> {
        self.require_admin(actor)?;
        if actor == user_id {
            return Err(AdminError::Conflict);
        }
        let state = self.accounts.load().map_err(|_| AdminError::Unavailable)?;
        let username = state
            .accounts()
            .get(&user_id)
            .ok_or(AdminError::NotFound)?
            .username()
            .as_str()
            .to_owned();
        let actor_role = self
            .roles
            .role(actor)
            .map_err(|_| AdminError::Unavailable)?;
        let target_role = self
            .roles
            .role(user_id)
            .map_err(|_| AdminError::Unavailable)?;
        if target_role == UserRole::Owner
            || (target_role == UserRole::Administrator && actor_role != UserRole::Owner)
        {
            return Err(AdminError::Conflict);
        }
        if !self
            .accounts
            .delete_account(&user_id)
            .map_err(|_| AdminError::Unavailable)?
        {
            return Err(AdminError::NotFound);
        }
        if let Some(path) = &self.linux_login_file {
            LinuxLoginStore::new(path)
                .remove(&username)
                .map_err(|_| AdminError::Unavailable)?;
        }
        self.sync_linux_login();
        Ok(())
    }

    fn reset_password(
        &self,
        actor: UserId,
        user_id: UserId,
        password: String,
    ) -> Result<(), AdminError> {
        self.require_admin(actor)?;
        let mut state = self.accounts.load().map_err(|_| AdminError::Unavailable)?;
        let account = state.accounts().get(&user_id).ok_or(AdminError::NotFound)?;
        let username = account.username().as_str().to_owned();
        let display_name = account.display_name().to_owned();
        let linux_hash = if self.linux_login_file.is_some() {
            Some(password_hash(&password).map_err(|_| AdminError::Unavailable)?)
        } else {
            None
        };
        self.passwords()?
            .reset_password(
                &mut state,
                user_id,
                password,
                UnixTimestamp::now().map_err(|_| AdminError::Unavailable)?,
            )
            .map_err(|_| AdminError::Invalid)?;
        self.accounts
            .store(&state)
            .map_err(|_| AdminError::Unavailable)?;
        if let (Some(path), Some(hash)) = (&self.linux_login_file, linux_hash) {
            let active = state
                .accounts()
                .get(&user_id)
                .is_some_and(rumahl_core::LocalAccount::can_authenticate);
            LinuxLoginStore::new(path)
                .upsert_hash(&username, &display_name, &hash, active)
                .map_err(|_| AdminError::Unavailable)?;
        }
        self.sync_linux_login();
        Ok(())
    }

    fn list_sessions(&self, actor: UserId) -> Result<Vec<AdminSession>, AdminError> {
        self.require_admin(actor)?;
        let state = self.accounts.load().map_err(|_| AdminError::Unavailable)?;
        let now = UnixTimestamp::now().map_err(|_| AdminError::Unavailable)?;
        let clients = self.sessions.client_records().unwrap_or_default();
        let mut sessions = state
            .sessions()
            .sessions()
            .iter()
            .map(|session| {
                session_view(&state, session, now, clients.get(session.session_id()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        sessions.sort_by_key(|session| std::cmp::Reverse(session.last_seen_at));
        Ok(sessions)
    }

    fn revoke_session(
        &self,
        actor: UserId,
        session_id: rumahl_core::SessionId,
    ) -> Result<(), AdminError> {
        self.require_admin(actor)?;
        let now = UnixTimestamp::now().map_err(|_| AdminError::Unavailable)?;
        match self.sessions.revoke_by_id(session_id, now) {
            Ok(true) => Ok(()),
            Ok(false) => Err(AdminError::NotFound),
            Err(BrowserSessionError::InvalidProof | BrowserSessionError::Storage) => {
                Err(AdminError::Unavailable)
            }
        }
    }

    fn list_user_sessions(&self, actor: UserId) -> Result<Vec<AdminSession>, AdminError> {
        let state = self.accounts.load().map_err(|_| AdminError::Unavailable)?;
        let now = UnixTimestamp::now().map_err(|_| AdminError::Unavailable)?;
        let clients = self.sessions.client_records().unwrap_or_default();
        let mut sessions = state
            .sessions()
            .sessions_for_user(&actor)
            .map(|session| {
                session_view(&state, session, now, clients.get(session.session_id()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        sessions.sort_by_key(|session| std::cmp::Reverse(session.last_seen_at));
        Ok(sessions)
    }

    fn revoke_user_session(
        &self,
        actor: UserId,
        session_id: rumahl_core::SessionId,
    ) -> Result<(), AdminError> {
        let state = self.accounts.load().map_err(|_| AdminError::Unavailable)?;
        let Some(session) = state.sessions().get(&session_id) else {
            return Err(AdminError::NotFound);
        };
        if *session.user_id() != actor {
            return Err(AdminError::NotFound);
        }
        let now = UnixTimestamp::now().map_err(|_| AdminError::Unavailable)?;
        match self.sessions.revoke_by_id(session_id, now) {
            Ok(true) => Ok(()),
            Ok(false) => Err(AdminError::NotFound),
            Err(BrowserSessionError::InvalidProof | BrowserSessionError::Storage) => {
                Err(AdminError::Unavailable)
            }
        }
    }

    fn audit(
        &self,
        actor: UserId,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<AdminAuditEntry>, AdminError> {
        self.require_admin(actor)?;
        let Some(audit) = &self.audit else {
            return Ok(Vec::new());
        };
        audit
            .query_system(&AuditQuery {
                limit,
                offset,
                ..AuditQuery::default()
            })
            .map(|events| {
                events
                    .into_iter()
                    .map(|event| AdminAuditEntry {
                        sequence: event.sequence,
                        at: event.at.as_seconds(),
                        actor: event.actor.encode(),
                        action: event.action.as_str().to_owned(),
                        outcome: event.outcome.as_str().to_owned(),
                        target: event.target,
                    })
                    .collect()
            })
            .map_err(|_| AdminError::Unavailable)
    }

    fn list_policy_assignments(
        &self,
        actor: UserId,
    ) -> Result<Vec<AdminPolicyAssignment>, AdminError> {
        self.require_admin(actor)?;
        let assignments = self
            .policies
            .assignments()
            .map_err(|_| AdminError::Unavailable)?;
        Ok(assignments
            .into_iter()
            .map(|assignment| AdminPolicyAssignment {
                subject: assignment.subject.encode(),
                key: assignment.key.to_string(),
                value: match &assignment.value {
                    rumahl_core::PolicyValue::Boolean(value) => serde_json::json!(value),
                    rumahl_core::PolicyValue::Number(value) => serde_json::json!(value),
                    rumahl_core::PolicyValue::Text(value) => serde_json::json!(value),
                    rumahl_core::PolicyValue::List(values) => serde_json::json!(values),
                },
            })
            .collect())
    }

    fn set_policy_assignment(
        &self,
        actor: UserId,
        subject: rumahl_core::PolicySubject,
        key: rumahl_core::PolicyKey,
        value: Option<rumahl_core::PolicyValue>,
    ) -> Result<(), AdminError> {
        self.require_admin(actor)?;
        let error = match self.policies.set_assignment(subject, key, value) {
            Ok(()) => return Ok(()),
            Err(error) => error,
        };
        Err(match error {
            PolicyStoreError::InvalidPolicy(_) => AdminError::Invalid,
            PolicyStoreError::UnknownSubject | PolicyStoreError::UnknownGroup => {
                AdminError::NotFound
            }
            PolicyStoreError::DuplicateGroupName => AdminError::Conflict,
            PolicyStoreError::Storage | PolicyStoreError::LockPoisoned => AdminError::Unavailable,
        })
    }

    fn list_groups(&self, actor: UserId) -> Result<Vec<AdminGroup>, AdminError> {
        self.require_admin(actor)?;
        let groups = self
            .policies
            .groups()
            .map_err(|_| AdminError::Unavailable)?;
        Ok(groups
            .into_iter()
            .map(|group| AdminGroup {
                id: group.id.to_string(),
                name: group.name,
                members: group.members.iter().map(|user| user.to_string()).collect(),
            })
            .collect())
    }

    fn create_group(&self, actor: UserId, name: &str) -> Result<AdminGroup, AdminError> {
        self.require_admin(actor)?;
        let group = match self.policies.create_group(name) {
            Ok(group) => group,
            Err(error) => {
                return Err(match error {
                    PolicyStoreError::InvalidPolicy(_) => AdminError::Invalid,
                    PolicyStoreError::DuplicateGroupName => AdminError::Conflict,
                    PolicyStoreError::Storage | PolicyStoreError::LockPoisoned => {
                        AdminError::Unavailable
                    }
                    PolicyStoreError::UnknownSubject | PolicyStoreError::UnknownGroup => {
                        AdminError::NotFound
                    }
                });
            }
        };
        Ok(AdminGroup {
            id: group.id.to_string(),
            name: group.name,
            members: Vec::new(),
        })
    }

    fn delete_group(&self, actor: UserId, id: rumahl_core::GroupId) -> Result<(), AdminError> {
        self.require_admin(actor)?;
        match self.policies.delete_group(&id) {
            Ok(()) => Ok(()),
            Err(PolicyStoreError::UnknownGroup) => Err(AdminError::NotFound),
            Err(PolicyStoreError::Storage | PolicyStoreError::LockPoisoned) => {
                Err(AdminError::Unavailable)
            }
            Err(
                PolicyStoreError::InvalidPolicy(_)
                | PolicyStoreError::UnknownSubject
                | PolicyStoreError::DuplicateGroupName,
            ) => Err(AdminError::Invalid),
        }
    }

    fn update_group_members(
        &self,
        actor: UserId,
        id: rumahl_core::GroupId,
        add: Vec<UserId>,
        remove: Vec<UserId>,
    ) -> Result<AdminGroup, AdminError> {
        self.require_admin(actor)?;
        let group = match self.policies.update_members(&id, &add, &remove) {
            Ok(group) => group,
            Err(error) => {
                return Err(match error {
                    PolicyStoreError::UnknownGroup => AdminError::NotFound,
                    PolicyStoreError::UnknownSubject => AdminError::NotFound,
                    PolicyStoreError::Storage | PolicyStoreError::LockPoisoned => {
                        AdminError::Unavailable
                    }
                    PolicyStoreError::InvalidPolicy(_) | PolicyStoreError::DuplicateGroupName => {
                        AdminError::Invalid
                    }
                });
            }
        };
        Ok(AdminGroup {
            id: group.id.to_string(),
            name: group.name,
            members: group.members.iter().map(|user| user.to_string()).collect(),
        })
    }
}

fn session_view(
    state: &rumahl_core::AccountState,
    session: &AccountSession,
    now: UnixTimestamp,
    client: Option<&SessionClientRecord>,
) -> Result<AdminSession, AdminError> {
    let account = state
        .accounts()
        .get(session.user_id())
        .ok_or(AdminError::Unavailable)?;
    Ok(AdminSession {
        session_id: session.session_id().to_string(),
        user_id: session.user_id().to_string(),
        username: account.username().as_str().to_owned(),
        display_name: account.display_name().to_owned(),
        authenticated_at: session.authenticated_at().as_seconds(),
        last_seen_at: session.last_seen_at().as_seconds(),
        expires_at: session.expires_at().as_seconds(),
        revoked_at: session.revoked_at().map(|at| at.as_seconds()),
        active: session.is_active_at(now),
        current: false,
        user_agent: client.and_then(|client| client.user_agent.clone()),
        ip_address: client.and_then(|client| client.ip_address.clone()),
        mac_address: client.and_then(|client| client.mac_address.clone()),
    })
}

fn status_name(status: AccountStatus) -> &'static str {
    match status {
        AccountStatus::Active => "active",
        AccountStatus::Locked => "locked",
        AccountStatus::Disabled => "disabled",
    }
}

fn parse_status(value: &str) -> Result<AccountStatus, AdminError> {
    match value {
        "active" => Ok(AccountStatus::Active),
        "locked" => Ok(AccountStatus::Locked),
        "disabled" => Ok(AccountStatus::Disabled),
        _ => Err(AdminError::Invalid),
    }
}

fn core_role(role: ShellUserRole) -> UserRole {
    match role {
        ShellUserRole::User => UserRole::User,
        ShellUserRole::Manager => UserRole::Manager,
        ShellUserRole::Administrator => UserRole::Administrator,
        ShellUserRole::Owner => UserRole::Owner,
    }
}
