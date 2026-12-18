//! Atomic browser session creation and revocation; never rewrites account snapshots.
use rumahl_account_auth::{SessionToken, VerifiedLocalAccount};
use rumahl_core::{SessionId, UnixTimestamp};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::{
    collections::HashMap,
    path::Path,
    sync::Mutex,
    time::Duration,
};

/// Last observed client details for one browser session.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SessionClientRecord {
    pub user_agent: Option<String>,
    pub ip_address: Option<String>,
    pub mac_address: Option<String>,
    pub updated_at: u64,
}

pub struct SqliteBrowserSessionRepository {
    connection: Mutex<Connection>,
}

#[derive(Debug)]
pub enum BrowserSessionError {
    Storage,
    InvalidProof,
}
impl std::fmt::Display for BrowserSessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("browser session operation failed")
    }
}
impl std::error::Error for BrowserSessionError {}

impl SqliteBrowserSessionRepository {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, BrowserSessionError> {
        let connection = Connection::open(path).map_err(|_| BrowserSessionError::Storage)?;
        connection
            .busy_timeout(Duration::from_secs(5))
            .map_err(|_| BrowserSessionError::Storage)?;
        crate::identity_schema::initialize(&connection)
            .map_err(|_| BrowserSessionError::Storage)?;
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    pub fn create(
        &self,
        proof: VerifiedLocalAccount,
        expires_at: UnixTimestamp,
    ) -> Result<SessionToken, BrowserSessionError> {
        self.create_with_client(proof, expires_at, None, None, None)
    }

    /// Creates a browser session together with the first observed client
    /// device details (browser user agent, client IP and resolved MAC).
    pub fn create_with_client(
        &self,
        proof: VerifiedLocalAccount,
        expires_at: UnixTimestamp,
        user_agent: Option<&str>,
        ip_address: Option<&str>,
        mac_address: Option<&str>,
    ) -> Result<SessionToken, BrowserSessionError> {
        let at = i64::try_from(proof.authenticated_at().as_seconds())
            .map_err(|_| BrowserSessionError::InvalidProof)?;
        let expiry = i64::try_from(expires_at.as_seconds())
            .map_err(|_| BrowserSessionError::InvalidProof)?;
        if expiry <= at {
            return Err(BrowserSessionError::InvalidProof);
        }
        let token = SessionToken::generate().map_err(|_| BrowserSessionError::Storage)?;
        let session = SessionId::new();
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| BrowserSessionError::Storage)?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| BrowserSessionError::Storage)?;
        // Lock and compare both account status and exact verifier in the same
        // transaction that publishes the session and its credential digest.
        let valid: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM local_account a JOIN password_credential p USING(user_id)
             WHERE a.user_id = ?1 AND a.status = 'active' AND p.password_hash = ?2)",
            params![proof.user_id().to_string(), proof.password_hash().as_str()], |row| row.get(0)
        ).map_err(|_| BrowserSessionError::Storage)?;
        if !valid {
            return Err(BrowserSessionError::InvalidProof);
        }
        tx.execute("INSERT INTO account_session
            (session_id, user_id, authenticated_at, last_seen_at, reauthenticated_at, expires_at, revoked_at)
            VALUES (?1, ?2, ?3, ?3, ?3, ?4, NULL)",
            params![session.to_string(), proof.user_id().to_string(), at, expiry]).map_err(|_| BrowserSessionError::Storage)?;
        tx.execute(
            "INSERT INTO session_credential (token_digest, session_id, issued_at, revoked_at)
            VALUES (?1, ?2, ?3, NULL)",
            params![&token.digest().as_bytes()[..], session.to_string(), at],
        )
        .map_err(|_| BrowserSessionError::Storage)?;
        if user_agent.is_some() || ip_address.is_some() || mac_address.is_some() {
            tx.execute(
                "INSERT INTO session_client (session_id, user_agent, ip_address, mac_address, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![session.to_string(), user_agent, ip_address, mac_address, at],
            )
            .map_err(|_| BrowserSessionError::Storage)?;
        }
        tx.commit().map_err(|_| BrowserSessionError::Storage)?;
        Ok(token)
    }

    /// Updates the last-seen time and client details for an active credential.
    /// Existing values are preserved when a later observation omits a field.
    pub fn touch_client(
        &self,
        token: &SessionToken,
        now: UnixTimestamp,
        user_agent: Option<&str>,
        ip_address: Option<&str>,
        mac_address: Option<&str>,
    ) -> Result<bool, BrowserSessionError> {
        let at = i64::try_from(now.as_seconds()).map_err(|_| BrowserSessionError::Storage)?;
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| BrowserSessionError::Storage)?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| BrowserSessionError::Storage)?;
        let session: Option<String> = tx
            .query_row(
                "SELECT session_id FROM session_credential
                 WHERE token_digest = ?1 AND revoked_at IS NULL",
                [&token.digest().as_bytes()[..]],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| BrowserSessionError::Storage)?;
        let Some(session) = session else {
            return Ok(false);
        };
        let updated = tx
            .execute(
                "UPDATE account_session
                 SET last_seen_at = MAX(last_seen_at, MIN(MAX(?2, authenticated_at), expires_at - 1))
                 WHERE session_id = ?1 AND revoked_at IS NULL AND ?2 < expires_at",
                params![&session, at],
            )
            .map_err(|_| BrowserSessionError::Storage)?;
        if updated == 0 {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO session_client (session_id, user_agent, ip_address, mac_address, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(session_id) DO UPDATE SET
                 user_agent = COALESCE(excluded.user_agent, session_client.user_agent),
                 ip_address = COALESCE(excluded.ip_address, session_client.ip_address),
                 mac_address = COALESCE(excluded.mac_address, session_client.mac_address),
                 updated_at = excluded.updated_at",
            params![&session, user_agent, ip_address, mac_address, at],
        )
        .map_err(|_| BrowserSessionError::Storage)?;
        tx.commit().map_err(|_| BrowserSessionError::Storage)?;
        Ok(true)
    }

    /// Returns the stored client details keyed by session id.
    pub fn client_records(
        &self,
    ) -> Result<HashMap<SessionId, SessionClientRecord>, BrowserSessionError> {
        let connection = self
            .connection
            .lock()
            .map_err(|_| BrowserSessionError::Storage)?;
        let mut statement = connection
            .prepare(
                "SELECT session_id, user_agent, ip_address, mac_address, updated_at
                 FROM session_client",
            )
            .map_err(|_| BrowserSessionError::Storage)?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })
            .map_err(|_| BrowserSessionError::Storage)?;
        let mut records = HashMap::new();
        for row in rows {
            let (session_id, user_agent, ip_address, mac_address, updated_at) =
                row.map_err(|_| BrowserSessionError::Storage)?;
            let Ok(session_id) = SessionId::parse(&session_id) else {
                continue;
            };
            records.insert(
                session_id,
                SessionClientRecord {
                    user_agent,
                    ip_address,
                    mac_address,
                    updated_at: u64::try_from(updated_at).unwrap_or(0),
                },
            );
        }
        Ok(records)
    }

    /// Revokes one session by id. Returns whether an active session was found.
    pub fn revoke_by_id(
        &self,
        session_id: SessionId,
        now: UnixTimestamp,
    ) -> Result<bool, BrowserSessionError> {
        let at = i64::try_from(now.as_seconds()).map_err(|_| BrowserSessionError::Storage)?;
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| BrowserSessionError::Storage)?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| BrowserSessionError::Storage)?;
        let revoked = tx
            .execute(
                "UPDATE account_session SET revoked_at = MAX(?2, authenticated_at)
                 WHERE session_id = ?1 AND revoked_at IS NULL",
                params![session_id.to_string(), at],
            )
            .map_err(|_| BrowserSessionError::Storage)?;
        tx.execute(
            "UPDATE session_credential SET revoked_at = MAX(?2, issued_at)
             WHERE session_id = ?1 AND revoked_at IS NULL",
            params![session_id.to_string(), at],
        )
        .map_err(|_| BrowserSessionError::Storage)?;
        tx.commit().map_err(|_| BrowserSessionError::Storage)?;
        Ok(revoked > 0)
    }

    /// Idempotently revoke the OS session as well as its credentials. OIDC and
    /// WebSocket authentication observe the same durable session revocation.
    pub fn revoke(
        &self,
        token: &SessionToken,
        now: UnixTimestamp,
    ) -> Result<(), BrowserSessionError> {
        let at = i64::try_from(now.as_seconds()).map_err(|_| BrowserSessionError::Storage)?;
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| BrowserSessionError::Storage)?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| BrowserSessionError::Storage)?;
        let session: Option<String> = tx
            .query_row(
                "SELECT session_id FROM session_credential WHERE token_digest = ?1",
                [&token.digest().as_bytes()[..]],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| BrowserSessionError::Storage)?;
        if let Some(session) = session {
            tx.execute(
                "UPDATE account_session SET revoked_at = MAX(?2, authenticated_at)
                WHERE session_id = ?1 AND revoked_at IS NULL",
                params![session, at],
            )
            .map_err(|_| BrowserSessionError::Storage)?;
            tx.execute(
                "UPDATE session_credential SET revoked_at = MAX(?2, issued_at)
                WHERE session_id = ?1 AND revoked_at IS NULL",
                params![session, at],
            )
            .map_err(|_| BrowserSessionError::Storage)?;
        }
        tx.commit().map_err(|_| BrowserSessionError::Storage)
    }
}
