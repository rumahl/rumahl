//! SQLite implementation of the `rumahl-core` platform snapshot repository.
//!
//! The adapter owns persistence encoding and database behavior. Domain types
//! remain in `rumahl-core` and every loaded value is reconstructed through
//! the public core constructors before platform recovery can commit it.

mod account_repository;
mod account_roles;
mod app_database_provider;
mod app_operation_repository;
mod audit_log;
mod backup;
mod field_cipher;
mod identity_schema;
mod local_account_administration_repository;
mod oidc_access_token_store;
mod oidc_authorization_store;
mod oidc_client_repository;
mod oidc_refresh_token_store;
mod oidc_schema;
mod os_mode;
mod password_credential_repository;
mod repository;
mod schema;
mod secret_store;
mod session_credential_repository;
mod wire;

pub use account_repository::{SqliteAccountStateRepository, SqliteAccountStateRepositoryError};
pub use account_roles::{AccountRoleError, SqliteAccountRoles};
pub use app_database_provider::{SqliteAppDatabaseProvider, SqliteAppDatabaseProviderError};
pub use app_operation_repository::{
    SqliteAppOperationRepository, SqliteAppOperationRepositoryError,
};
pub use audit_log::{MAX_RECENT_EVENTS, SqliteAuditLog, SqliteAuditLogError};
pub use backup::{SqliteBackupError, backup_database, checkpoint_and_sync};
pub use field_cipher::{FieldCipherError, FieldEnvelope, FieldKeyProvider, open_field, seal_field};
pub use local_account_administration_repository::{
    SqliteLocalAccountAdministrationRepository, SqliteLocalAccountAdministrationRepositoryError,
};
pub use oidc_access_token_store::{SqliteOidcAccessTokenStore, SqliteOidcAccessTokenStoreError};
pub use oidc_authorization_store::{
    SqliteOidcAuthorizationStore, SqliteOidcAuthorizationStoreError,
};
pub use oidc_client_repository::{SqliteOidcClientRepository, SqliteOidcClientRepositoryError};
pub use oidc_refresh_token_store::{SqliteOidcRefreshTokenStore, SqliteOidcRefreshTokenStoreError};
pub use os_mode::SqliteOsModeRepository;
pub use password_credential_repository::{
    SqlitePasswordCredentialRepository, SqlitePasswordCredentialRepositoryError,
};
pub use repository::{SqliteSnapshotRepository, SqliteSnapshotRepositoryError};
pub use schema::{SCHEMA_VERSION, SchemaVersionError, schema_version, verify_schema};
pub use secret_store::{
    SecretEncryptionKey, SecretEncryptionKeyId, SecretEncryptionKeyIdError,
    SecretEncryptionKeyProvider, SqliteSecretStore, SqliteSecretStoreError,
};
pub use session_credential_repository::{
    SqliteSessionCredentialRepository, SqliteSessionCredentialRepositoryError,
};

mod browser_session_repository;
pub use browser_session_repository::{
    BrowserSessionError, SessionClientRecord, SqliteBrowserSessionRepository,
};

mod shell_preferences;
pub use shell_preferences::SqliteShellPreferences;
mod home_personal_files;
mod personal_files;
mod policy_store;
pub use home_personal_files::HomePersonalFiles;
pub use personal_files::SqlitePersonalFiles;
pub use policy_store::{GroupRecord, PolicyStoreError, SqlitePolicyStore};
mod weather_warnings;
pub use weather_warnings::SqliteWeatherWarnings;

mod app_settings;
mod local_field_key;
mod network_grants;
pub use app_settings::{
    AppSettingStoreError, AppSettingWrite, SqliteAppSettings, StoredAppSetting,
};
pub use local_field_key::{LocalFieldKeyError, LocalFieldKeyProvider};
pub use network_grants::{NetworkGrantStoreError, SqliteNetworkGrants, StoredNetworkGrant};
