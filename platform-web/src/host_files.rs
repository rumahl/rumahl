//! Host filesystem browsing and the writable home area for the file explorer.
//!
//! The explorer can browse the managed personal store (the `files` API) and, in
//! advanced mode or above, the real host roots: `/apps`, the protected
//! `/system` tree and the calling user's own home. Paths are always relative to
//! a named area root and validated by the provider, never raw absolute host
//! paths from the client. Only the home/shared areas are writable; installed
//! apps and the system tree stay read-only for the shell.
use crate::{
    GatewayState,
    preferences::{error, user},
    server::{record_audit, secure_headers},
};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use rumahl_core::{AuditAction, AuditOutcome, BrowserProfileId, UserId};
use std::{collections::HashMap, sync::Arc};

/// One entry of a host directory listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostEntry {
    pub name: String,
    pub directory: bool,
    /// A validated OS shortcut/link that browses as its target directory.
    pub link: bool,
    pub size: u64,
    pub modified: u64,
    pub created: u64,
    pub accessed: u64,
    pub mode: u32,
}

/// Named roots the explorer addresses. `Home` is the calling user's own home.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostArea {
    Root,
    Users,
    Apps,
    System,
    Home,
    Shared,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostError {
    Missing,
    Invalid,
    Denied,
    Unavailable,
    Limit,
}

/// Persistence boundary for the real host roots the explorer may browse.
///
/// The calling user is always part of the request: `Home` resolves to that
/// user's home directory, and no area ever inherits another user's path.
/// Writes are only honored for `Home`; implementations must refuse the other
/// areas.
pub trait HostFiles: Send + Sync + 'static {
    fn list(&self, area: HostArea, path: &str, user: UserId) -> Result<Vec<HostEntry>, HostError>;
    fn read(
        &self,
        area: HostArea,
        path: &str,
        user: UserId,
    ) -> Result<(String, Vec<u8>), HostError>;
    /// Replaces or creates one file inside the user's home.
    fn write(&self, area: HostArea, path: &str, user: UserId, data: &[u8])
    -> Result<(), HostError>;
    /// Creates a file or directory named `name` inside `parent`.
    fn create(
        &self,
        area: HostArea,
        parent: &str,
        name: &str,
        directory: bool,
        user: UserId,
    ) -> Result<(), HostError>;
    /// Returns an entry's own name and whether it is a directory, without
    /// reading its content or listing a whole folder.
    fn stat(&self, area: HostArea, path: &str, user: UserId) -> Result<(String, bool), HostError>;
    /// The caller's account name, used to validate the `/user/<name>` form of
    /// an internal path. It is never another user's name.
    fn username(&self, user: UserId) -> Result<String, HostError>;
    /// Removes a file or an empty directory from the user's home.
    fn remove(&self, area: HostArea, path: &str, user: UserId) -> Result<(), HostError>;
    /// Renames one entry inside the user's home.
    fn rename(&self, area: HostArea, path: &str, name: &str, user: UserId)
    -> Result<(), HostError>;
    /// Moves one file or directory to another folder inside the writable
    /// home/shared tree.
    fn move_entry(
        &self,
        area: HostArea,
        path: &str,
        parent: &str,
        name: &str,
        user: UserId,
    ) -> Result<(), HostError>;
    /// Changes the POSIX permission bits (0..=0o777) of one home/shared entry.
    fn set_mode(
        &self,
        area: HostArea,
        path: &str,
        mode: u32,
        user: UserId,
    ) -> Result<(), HostError>;
}

/// Mirrors the personal-files body limit; a host write is a user document too.
pub(crate) const MAX_WRITE_BYTES: usize = rumahl_core::MAX_PERSONAL_FILE_BYTES as usize;
const MAX_NAME_BYTES: usize = 255;

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new()
        .route(
            "/api/v1/shell/fs",
            get(list).post(create).put(rename).delete(remove),
        )
        .route(
            "/api/v1/shell/fs/content",
            get(download)
                .put(write)
                .layer(DefaultBodyLimit::max(MAX_WRITE_BYTES)),
        )
        .route("/api/v1/shell/fs/move", axum::routing::put(move_entry))
        .route("/api/v1/shell/fs/resolve", get(resolve_path))
        .route(
            "/api/v1/shell/fs/permissions",
            axum::routing::put(set_permissions),
        )
}

fn parse_area(value: &str) -> Option<HostArea> {
    match value {
        "root" => Some(HostArea::Root),
        "users" | "user" => Some(HostArea::Users),
        "apps" => Some(HostArea::Apps),
        "system" => Some(HostArea::System),
        "home" => Some(HostArea::Home),
        "shared" => Some(HostArea::Shared),
        _ => None,
    }
}

pub(crate) fn area_name(area: HostArea) -> &'static str {
    match area {
        HostArea::Root => "root",
        HostArea::Users => "users",
        HostArea::Apps => "apps",
        HostArea::System => "system",
        HostArea::Home => "home",
        HostArea::Shared => "shared",
    }
}

/// One parsed path. The desktop is the real `/user/<name>/Desktop` folder,
/// home carries the account name from the absolute OS path, and apps/system
/// map to their real host roots.
#[derive(Debug, PartialEq, Eq)]
enum PathTarget {
    Root,
    Users,
    Shared {
        relative: String,
    },
    Desktop {
        username: Option<String>,
    },
    Home {
        username: Option<String>,
        relative: String,
    },
    Host {
        area: HostArea,
        relative: String,
    },
}

/// Parses an OS path into one target:
///
/// * `/`, `/user/`, `/user/<username>/Documents`, `/user/<username>/Desktop`,
///   `/apps/...` and `/system/...` — the real absolute OS paths.
/// * `/home/<username>/...`, `rumahl://home/...`, `rumahl://apps/...`,
///   `rumahl://system/...` and `rumahl://desktop` — accepted legacy aliases.
///
/// No form can reach another user's home: the account name in
/// `/user/<name>` must be the caller's, and `..` never escapes an area. There
/// are no drive letters and no arbitrary host paths.
fn parse_path(value: &str) -> Option<PathTarget> {
    const MAX_PATH_BYTES: usize = 4096;
    const MAX_NAME_BYTES: usize = 255;
    if value.is_empty()
        || value.len() > MAX_PATH_BYTES
        || value.contains(['\\', '\0'])
        || value.chars().any(char::is_control)
    {
        return None;
    }
    if value.chars().all(|character| character == '/') {
        return Some(PathTarget::Root);
    }
    if let Some(rest) = value.strip_prefix('/') {
        let mut parts = rest
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".");
        let area = parts.next()?.to_ascii_lowercase();
        let segments: Vec<&str> = parts.collect();
        if segments
            .iter()
            .any(|segment| *segment == ".." || segment.len() > MAX_NAME_BYTES)
        {
            return None;
        }
        let relative = segments.join("/");
        return match area.as_str() {
            "user" => {
                if relative.is_empty() {
                    return Some(PathTarget::Users);
                }
                if relative == "shared" {
                    return Some(PathTarget::Shared {
                        relative: String::new(),
                    });
                }
                if let Some(rest) = relative.strip_prefix("shared/") {
                    return Some(PathTarget::Shared {
                        relative: rest.to_owned(),
                    });
                }
                let (username, rest) = relative.split_once('/').unwrap_or((&relative, ""));
                if username.is_empty() || username == "." || username == ".." {
                    return None;
                }
                let (first, tail) = rest.split_once('/').unwrap_or((rest, ""));
                if first.eq_ignore_ascii_case("desktop") {
                    if tail.is_empty() {
                        Some(PathTarget::Desktop {
                            username: Some(username.to_owned()),
                        })
                    } else {
                        Some(PathTarget::Home {
                            username: Some(username.to_owned()),
                            relative: format!("Desktop/{tail}"),
                        })
                    }
                } else {
                    Some(PathTarget::Home {
                        username: Some(username.to_owned()),
                        relative: rest.to_owned(),
                    })
                }
            }
            "home" => {
                let (username, rest) = relative.split_once('/').unwrap_or((&relative, ""));
                if username.is_empty() || username == "." || username == ".." {
                    return None;
                }
                let (first, tail) = rest.split_once('/').unwrap_or((rest, ""));
                let relative = if first.eq_ignore_ascii_case("desktop") {
                    format!("Desktop/{tail}")
                } else {
                    rest.to_owned()
                };
                Some(PathTarget::Home {
                    username: Some(username.to_owned()),
                    relative,
                })
            }
            "apps" => Some(PathTarget::Host {
                area: HostArea::Apps,
                relative,
            }),
            "system" => Some(PathTarget::Host {
                area: HostArea::System,
                relative,
            }),
            _ => None,
        };
    }
    let (scheme, rest) = value.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("rumahl") {
        return None;
    }
    let mut parts = rest
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".");
    let area = parts.next()?.to_ascii_lowercase();
    let segments: Vec<&str> = parts.collect();
    if segments
        .iter()
        .any(|segment| *segment == ".." || segment.len() > MAX_NAME_BYTES)
    {
        return None;
    }
    let relative = segments.join("/");
    match area.as_str() {
        "home" => Some(PathTarget::Home {
            username: None,
            relative,
        }),
        "apps" => Some(PathTarget::Host {
            area: HostArea::Apps,
            relative,
        }),
        "system" => Some(PathTarget::Host {
            area: HostArea::System,
            relative,
        }),
        "desktop" if relative.is_empty() => Some(PathTarget::Desktop { username: None }),
        _ => None,
    }
}

/// The absolute OS path of a user's home entry.
fn user_path(username: &str, relative: &str) -> String {
    if relative.is_empty() {
        format!("/user/{username}")
    } else {
        format!("/user/{username}/{relative}")
    }
}

/// The absolute OS path of an apps/system host entry.
fn area_path(area: HostArea, relative: &str) -> String {
    let root = match area {
        HostArea::Apps => "/apps",
        HostArea::System => "/system",
        HostArea::Root => "/",
        HostArea::Users => "/user/",
        HostArea::Home => "/user",
        HostArea::Shared => "/user/shared/",
    };
    if area == HostArea::Root {
        return if relative.is_empty() {
            "/".to_owned()
        } else {
            format!("/{relative}")
        };
    }
    let base = root.trim_end_matches('/');
    if relative.is_empty() {
        if area == HostArea::Users {
            "/user/".to_owned()
        } else {
            base.to_owned()
        }
    } else if area == HostArea::Users {
        format!("/user/{relative}")
    } else {
        format!("{base}/{relative}")
    }
}

fn fail(e: HostError) -> Response {
    error(match e {
        HostError::Missing => StatusCode::NOT_FOUND,
        HostError::Invalid => StatusCode::BAD_REQUEST,
        HostError::Denied => StatusCode::FORBIDDEN,
        HostError::Limit => StatusCode::PAYLOAD_TOO_LARGE,
        HostError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    })
}

/// Resolves the requested area and path and enforces the OS-mode gate: real
/// host roots are only visible from advanced mode upwards.
#[allow(clippy::type_complexity)]
async fn context(
    state: &Arc<GatewayState>,
    headers: &HeaderMap,
    query: &HashMap<String, String>,
) -> Result<(HostArea, String, Arc<dyn HostFiles>, UserId), Response> {
    let user = user(state, headers).await?;
    // list/read: area, path, device; rename adds name; create adds name and
    // directory. Anything else is refused before the provider is consulted.
    if query.len() < 2 || query.len() > 5 {
        return Err(error(StatusCode::BAD_REQUEST));
    }
    let Some(area) = query.get("area").and_then(|value| parse_area(value)) else {
        return Err(error(StatusCode::BAD_REQUEST));
    };
    let Some(device) = query
        .get("device")
        .and_then(|value| BrowserProfileId::parse(value))
    else {
        return Err(error(StatusCode::BAD_REQUEST));
    };
    let path = query.get("path").cloned().unwrap_or_default();
    authorize_area(state, user, device, area).await?;
    let Some(provider) = state.host_files.clone() else {
        return Err(error(StatusCode::SERVICE_UNAVAILABLE));
    };
    Ok((area, path, provider, user))
}

/// The user's own home is their data, not a system surface: it needs no
/// exposure mode. Installed apps and the system tree stay advanced-only, and a
/// policy can close the advanced areas for this account even when a stored
/// mode still says advanced.
async fn authorize_area(
    state: &Arc<GatewayState>,
    user: UserId,
    device: BrowserProfileId,
    area: HostArea,
) -> Result<(), Response> {
    if matches!(
        area,
        HostArea::Home | HostArea::Shared | HostArea::Root | HostArea::Users
    ) {
        return Ok(());
    }
    let Some(mode_repository) = state.os_mode.clone() else {
        return Err(error(StatusCode::SERVICE_UNAVAILABLE));
    };
    let mode = match tokio::task::spawn_blocking(move || mode_repository.load(user, device)).await {
        Ok(Ok(settings)) => settings.effective_mode(),
        Ok(Err(_)) => return Err(error(StatusCode::SERVICE_UNAVAILABLE)),
        Err(_) => return Err(error(StatusCode::SERVICE_UNAVAILABLE)),
    };
    if !mode.policy().can_browse_system_files() {
        return Err(error(StatusCode::FORBIDDEN));
    }
    if !state
        .policies
        .clone()
        .is_none_or(|policies| policies.advanced_mode_allowed(user))
    {
        return Err(error(StatusCode::FORBIDDEN));
    }
    Ok(())
}

/// Mutating requests need the origin check, exactly like every other write in
/// the shell; reads stay plain authenticated requests. A write that names
/// another user is refused outright: cross-user access is read-only.
fn allow_mutation(
    state: &GatewayState,
    headers: &HeaderMap,
    query: &HashMap<String, String>,
) -> Option<Response> {
    if query.contains_key("user") {
        return Some(error(StatusCode::FORBIDDEN));
    }
    if state.config.accepts_origin(headers) {
        None
    } else {
        Some(error(StatusCode::FORBIDDEN))
    }
}

#[allow(clippy::result_large_err)]
/// Authorizes an administrator to look into another account's home. Policy and
/// role both have to allow it, and every access is audited.
async fn authorize_cross_user(
    state: &Arc<GatewayState>,
    actor: UserId,
    username: &str,
) -> Result<UserId, Response> {
    // Without an administration there is nobody who could be an administrator:
    // the cross-user path is denied, not unavailable.
    let Some(admin) = state.admin.clone() else {
        return Err(error(StatusCode::FORBIDDEN));
    };
    // The role comes first: the user list below is administrator-only, so a
    // non-admin must never reach it (and must never learn account names).
    let role = match tokio::task::spawn_blocking({
        let admin = Arc::clone(&admin);
        move || admin.role(actor)
    })
    .await
    {
        Ok(Ok(role)) => role,
        Ok(Err(_)) => return Err(error(StatusCode::SERVICE_UNAVAILABLE)),
        Err(_) => return Err(error(StatusCode::SERVICE_UNAVAILABLE)),
    };
    if !role.is_administrator() {
        return Err(error(StatusCode::FORBIDDEN));
    }
    let users = match tokio::task::spawn_blocking({
        let admin = Arc::clone(&admin);
        move || admin.list_users(actor)
    })
    .await
    {
        Ok(Ok(users)) => users,
        Ok(Err(_)) => return Err(error(StatusCode::SERVICE_UNAVAILABLE)),
        Err(_) => return Err(error(StatusCode::SERVICE_UNAVAILABLE)),
    };
    let allowed = state
        .policies
        .clone()
        .is_some_and(|policies| policies.home_cross_user_read(actor));
    if !allowed {
        return Err(error(StatusCode::FORBIDDEN));
    }
    let target = users
        .iter()
        .find(|candidate| candidate.username.eq_ignore_ascii_case(username))
        .ok_or_else(|| error(StatusCode::NOT_FOUND))?;
    let id = UserId::parse(&target.id).map_err(|_| error(StatusCode::NOT_FOUND))?;
    record_audit(
        state,
        rumahl_core::AuditActor::User(actor),
        AuditAction::Maintenance,
        AuditOutcome::Success,
        Some(&format!("home-cross-read:{username}")),
    );
    Ok(id)
}

#[allow(clippy::result_large_err)]
fn name_of(query: &HashMap<String, String>) -> Result<String, Response> {
    let Some(name) = query.get("name") else {
        return Err(error(StatusCode::BAD_REQUEST));
    };
    if name.is_empty()
        || name.len() > MAX_NAME_BYTES
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', '\0'])
        || name.chars().any(char::is_control)
    {
        return Err(error(StatusCode::BAD_REQUEST));
    }
    Ok(name.clone())
}

/// Resolves a typed OS path for the address bar: it decides whether the target
/// is a folder or a file, whether it exists, and whether the caller may see
/// that area. The frontend never interprets host paths itself.
async fn resolve_path(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let user = match user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    if query.len() != 2 {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(device) = query
        .get("device")
        .and_then(|value| BrowserProfileId::parse(value))
    else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Some(raw) = query.get("path") else {
        return error(StatusCode::BAD_REQUEST);
    };
    let target = match parse_path(raw) {
        Some(target) => target,
        None => return error(StatusCode::BAD_REQUEST),
    };
    let (path, uri, area, relative, name, directory, writable, id, trail) = match target {
        PathTarget::Root => (
            "/".to_owned(),
            "/".to_owned(),
            "root",
            String::new(),
            "Root".to_owned(),
            true,
            false,
            None,
            None,
        ),
        PathTarget::Users => (
            "/user/".to_owned(),
            "/user/".to_owned(),
            "users",
            String::new(),
            "user".to_owned(),
            true,
            false,
            None,
            None,
        ),
        PathTarget::Shared { relative } => {
            let Some(provider) = state.host_files.clone() else {
                return error(StatusCode::SERVICE_UNAVAILABLE);
            };
            let requested = relative.clone();
            let (name, directory) = match tokio::task::spawn_blocking(move || {
                provider.stat(HostArea::Shared, &requested, user)
            })
            .await
            {
                Ok(Ok(entry)) => entry,
                Ok(Err(failure)) => return fail(failure),
                Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
            };
            let canonical = if relative.is_empty() {
                "/user/shared/".to_owned()
            } else {
                format!("/user/shared/{relative}")
            };
            let name = if relative.is_empty() {
                "Shared".to_owned()
            } else {
                name
            };
            (
                canonical.clone(),
                canonical,
                "shared",
                relative,
                name,
                directory,
                true,
                None,
                None,
            )
        }
        PathTarget::Desktop { username } => {
            let Some(provider) = state.host_files.clone() else {
                return error(StatusCode::SERVICE_UNAVAILABLE);
            };
            let user_for_name = user;
            let account =
                match tokio::task::spawn_blocking(move || provider.username(user_for_name)).await {
                    Ok(Ok(name)) => name,
                    Ok(Err(failure)) => return fail(failure),
                    Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
                };
            if let Some(requested) = username
                && !requested.eq_ignore_ascii_case(&account)
            {
                // Another account's desktop is their read-only home folder,
                // never the caller's virtual desktop.
                let owner = match authorize_cross_user(&state, user, &requested).await {
                    Ok(target) => target,
                    Err(response) => return response,
                };
                let Some(provider) = state.host_files.clone() else {
                    return error(StatusCode::SERVICE_UNAVAILABLE);
                };
                let (name, directory) = match tokio::task::spawn_blocking(move || {
                    provider.stat(HostArea::Home, "Desktop", owner)
                })
                .await
                {
                    Ok(Ok(entry)) => entry,
                    Ok(Err(failure)) => return fail(failure),
                    Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
                };
                let canonical = user_path(&requested, "Desktop");
                (
                    canonical.clone(),
                    canonical,
                    "home",
                    "Desktop".to_owned(),
                    name,
                    directory,
                    false,
                    None,
                    None,
                )
            } else {
                let canonical = user_path(&account, "Desktop");
                (
                    canonical.clone(),
                    canonical,
                    "desktop",
                    String::new(),
                    "Desktop".to_owned(),
                    true,
                    true,
                    None,
                    None,
                )
            }
        }
        PathTarget::Host { area, relative } => {
            if let Err(response) = authorize_area(&state, user, device, area).await {
                return response;
            }
            let Some(provider) = state.host_files.clone() else {
                return error(StatusCode::SERVICE_UNAVAILABLE);
            };
            let canonical = area_path(area, &relative);
            let requested = relative.clone();
            match tokio::task::spawn_blocking(move || provider.stat(area, &requested, user)).await {
                Ok(Ok((name, directory))) => (
                    canonical.clone(),
                    canonical,
                    area_name(area),
                    relative,
                    name,
                    directory,
                    false,
                    None,
                    None,
                ),
                Ok(Err(failure)) => return fail(failure),
                Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
            }
        }
        PathTarget::Home { username, relative } => {
            // The account name in an internal path must be the caller's, or an
            // administrator opening another home under the cross-user policy.
            let Some(provider) = state.host_files.clone() else {
                return error(StatusCode::SERVICE_UNAVAILABLE);
            };
            let user_for_name = user;
            let account =
                match tokio::task::spawn_blocking(move || provider.username(user_for_name)).await {
                    Ok(Ok(name)) => name,
                    Ok(Err(failure)) => return fail(failure),
                    Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
                };
            let cross_user = username
                .as_deref()
                .is_some_and(|name| !name.eq_ignore_ascii_case(&account));
            let mut owner = user;
            if cross_user {
                let Some(username) = username.as_deref() else {
                    unreachable!("the branch above checked for a name");
                };
                owner = match authorize_cross_user(&state, user, username).await {
                    Ok(target) => target,
                    Err(response) => return response,
                };
            }
            let Some(provider) = state.host_files.clone() else {
                return error(StatusCode::SERVICE_UNAVAILABLE);
            };
            let requested = relative.clone();
            let (name, directory) = match tokio::task::spawn_blocking(move || {
                provider.stat(HostArea::Home, &requested, owner)
            })
            .await
            {
                Ok(Ok(entry)) => entry,
                Ok(Err(failure)) => return fail(failure),
                Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
            };
            // The personal store is the same home, so the caller's own path
            // carries its stable ids and trail. Another account's home stays
            // read-only with neither: it is never the caller's store.
            let (id, trail) = if cross_user {
                (None, None)
            } else {
                match state.files.clone() {
                    Some(files) => {
                        let requested = relative.clone();
                        match tokio::task::spawn_blocking(move || {
                            files.path_trail(user, &requested)
                        })
                        .await
                        {
                            Ok(Ok(entries)) => {
                                let trail = entries
                                    .iter()
                                    .map(|entry| {
                                        serde_json::json!({
                                            "id": entry.id,
                                            "name": entry.name,
                                            "directory": entry.directory,
                                        })
                                    })
                                    .collect::<Vec<_>>();
                                let id = entries
                                    .last()
                                    .map(|entry| entry.id.clone())
                                    .unwrap_or_else(|| "root".to_owned());
                                (Some(id), Some(trail))
                            }
                            Ok(Err(_)) => (None, None),
                            Err(_) => return error(StatusCode::SERVICE_UNAVAILABLE),
                        }
                    }
                    None => (None, None),
                }
            };
            let home_account = if cross_user {
                username.clone().unwrap_or_default()
            } else {
                account
            };
            let canonical = user_path(&home_account, &relative);
            (
                canonical.clone(),
                canonical,
                "home",
                relative,
                name,
                directory,
                !cross_user,
                id,
                trail,
            )
        }
    };
    let mut response = axum::Json(serde_json::json!({
        "fsVersion": 1,
        "path": path,
        "uri": uri,
        "area": area,
        "relative": relative,
        "name": name,
        "directory": directory,
        "writable": writable,
        "id": id,
        "trail": trail,
    }))
    .into_response();
    secure_headers(&mut response);
    response
}

/// Records one home mutation, success or failure, in the central audit log.
fn audit_change(
    state: &GatewayState,
    user: UserId,
    area: HostArea,
    path: &str,
    outcome: AuditOutcome,
) {
    let target = format!("{}:{path}", area_name(area));
    record_audit(
        state,
        rumahl_core::AuditActor::User(user),
        AuditAction::HostFileChanged,
        outcome,
        Some(&target),
    );
}

/// Resolves who a read request acts for. Without a `user` parameter it is the
/// caller; with one it must be an administrator opening another home under the
/// cross-user policy. Writes never carry `user`.
async fn read_actor(
    state: &Arc<GatewayState>,
    query: &HashMap<String, String>,
    area: HostArea,
    caller: UserId,
) -> Result<UserId, Response> {
    let Some(username) = query.get("user") else {
        return Ok(caller);
    };
    if username.is_empty() || username.len() > MAX_NAME_BYTES {
        return Err(error(StatusCode::BAD_REQUEST));
    }
    if !matches!(area, HostArea::Home | HostArea::Shared) {
        return Err(error(StatusCode::FORBIDDEN));
    }
    authorize_cross_user(state, caller, username).await
}

async fn list(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let (area, path, provider, user) = match context(&state, &headers, &query).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    let user = match read_actor(&state, &query, area, user).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let requested = path.clone();
    match tokio::task::spawn_blocking(move || provider.list(area, &requested, user)).await {
        Ok(Ok(entries)) => {
            let entries: Vec<_> = entries
                .into_iter()
                .map(|entry| {
                    serde_json::json!({
                        "name": entry.name,
                        "directory": entry.directory,
                        "link": entry.link,
                        "size": entry.size,
                        "modified": entry.modified,
                        "created": entry.created,
                        "accessed": entry.accessed,
                        "mode": entry.mode,
                    })
                })
                .collect();
            let mut response = axum::Json(serde_json::json!({
                "fsVersion": 1,
                "area": area_name(area),
                "path": path,
                "entries": entries,
            }))
            .into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(error)) => fail(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn download(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let (area, path, provider, user) = match context(&state, &headers, &query).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    let user = match read_actor(&state, &query, area, user).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    match tokio::task::spawn_blocking(move || provider.read(area, &path, user)).await {
        Ok(Ok((name, data))) => {
            let encoded = name
                .bytes()
                .map(|byte| format!("%{byte:02X}"))
                .collect::<String>();
            let mut response = data.into_response();
            secure_headers(&mut response);
            response
                .headers_mut()
                .insert("content-type", "application/octet-stream".parse().unwrap());
            response.headers_mut().insert(
                "content-disposition",
                format!("attachment; filename=\"download\"; filename*=UTF-8''{encoded}")
                    .parse()
                    .unwrap(),
            );
            response
        }
        Ok(Err(error)) => fail(error),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn write(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(response) = allow_mutation(&state, &headers, &query) {
        return response;
    }
    let (area, path, provider, user) = match context(&state, &headers, &query).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    if !matches!(area, HostArea::Home | HostArea::Shared) {
        return error(StatusCode::FORBIDDEN);
    }
    if body.len() > MAX_WRITE_BYTES {
        return error(StatusCode::PAYLOAD_TOO_LARGE);
    }
    // The account's per-file cap, as with personal-store uploads.
    let maximum = state
        .policies
        .clone()
        .map_or(rumahl_core::DEFAULT_MAX_FILE_BYTES, |engine| {
            engine.max_file_bytes(user)
        });
    if maximum < rumahl_core::UNLIMITED_QUOTA_BYTES && body.len() as u64 > maximum {
        return error(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let data = body.to_vec();
    let audited = path.clone();
    match tokio::task::spawn_blocking(move || provider.write(area, &path, user, &data)).await {
        Ok(Ok(())) => {
            audit_change(&state, user, area, &audited, AuditOutcome::Success);
            let mut response = StatusCode::NO_CONTENT.into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(error)) => {
            audit_change(&state, user, area, &audited, AuditOutcome::Failure);
            fail(error)
        }
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn create(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if let Some(response) = allow_mutation(&state, &headers, &query) {
        return response;
    }
    let (area, parent, provider, user) = match context(&state, &headers, &query).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    if !matches!(area, HostArea::Home | HostArea::Shared) {
        return error(StatusCode::FORBIDDEN);
    }
    let name = match name_of(&query) {
        Ok(name) => name,
        Err(response) => return response,
    };
    let directory = match query.get("directory").map(String::as_str) {
        Some("true") => true,
        Some("false") => false,
        _ => return error(StatusCode::BAD_REQUEST),
    };
    let audited = if parent.is_empty() {
        name.clone()
    } else {
        format!("{parent}/{name}")
    };
    match tokio::task::spawn_blocking(move || {
        provider.create(area, &parent, &name, directory, user)
    })
    .await
    {
        Ok(Ok(())) => {
            audit_change(&state, user, area, &audited, AuditOutcome::Success);
            let mut response = StatusCode::NO_CONTENT.into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(error)) => {
            audit_change(&state, user, area, &audited, AuditOutcome::Failure);
            fail(error)
        }
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn rename(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if let Some(response) = allow_mutation(&state, &headers, &query) {
        return response;
    }
    let (area, path, provider, user) = match context(&state, &headers, &query).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    if !matches!(area, HostArea::Home | HostArea::Shared) {
        return error(StatusCode::FORBIDDEN);
    }
    let name = match name_of(&query) {
        Ok(name) => name,
        Err(response) => return response,
    };
    let audited = path.clone();
    match tokio::task::spawn_blocking(move || provider.rename(area, &path, &name, user)).await {
        Ok(Ok(())) => {
            audit_change(&state, user, area, &audited, AuditOutcome::Success);
            let mut response = StatusCode::NO_CONTENT.into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(error)) => {
            audit_change(&state, user, area, &audited, AuditOutcome::Failure);
            fail(error)
        }
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn move_entry(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if let Some(response) = allow_mutation(&state, &headers, &query) {
        return response;
    }
    let (area, path, provider, user) = match context(&state, &headers, &query).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    if !matches!(area, HostArea::Home | HostArea::Shared) {
        return error(StatusCode::FORBIDDEN);
    }
    let Some(parent) = query.get("parent").cloned() else {
        return error(StatusCode::BAD_REQUEST);
    };
    let name = match name_of(&query) {
        Ok(name) => name,
        Err(response) => return response,
    };
    let audited = path.clone();
    match tokio::task::spawn_blocking(move || {
        provider.move_entry(area, &path, &parent, &name, user)
    })
    .await
    {
        Ok(Ok(())) => {
            audit_change(&state, user, area, &audited, AuditOutcome::Success);
            let mut response = StatusCode::NO_CONTENT.into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(error)) => {
            audit_change(&state, user, area, &audited, AuditOutcome::Failure);
            fail(error)
        }
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn remove(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if let Some(response) = allow_mutation(&state, &headers, &query) {
        return response;
    }
    let (area, path, provider, user) = match context(&state, &headers, &query).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    if !matches!(area, HostArea::Home | HostArea::Shared) {
        return error(StatusCode::FORBIDDEN);
    }
    let audited = path.clone();
    match tokio::task::spawn_blocking(move || provider.remove(area, &path, user)).await {
        Ok(Ok(())) => {
            audit_change(&state, user, area, &audited, AuditOutcome::Success);
            let mut response = StatusCode::NO_CONTENT.into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(error)) => {
            audit_change(&state, user, area, &audited, AuditOutcome::Failure);
            fail(error)
        }
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

/// Edits the POSIX mode of a file or folder inside the writable home/shared
/// trees. The path is resolved by the provider, never followed as a symlink.
async fn set_permissions(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if let Some(response) = allow_mutation(&state, &headers, &query) {
        return response;
    }
    let (area, path, provider, user) = match context(&state, &headers, &query).await {
        Ok(value) => value,
        Err(response) => return response,
    };
    if !matches!(area, HostArea::Home | HostArea::Shared) {
        return error(StatusCode::FORBIDDEN);
    }
    if path.is_empty() {
        return error(StatusCode::BAD_REQUEST);
    }
    let Some(mode) = query
        .get("mode")
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|mode| *mode <= 0o777)
    else {
        return error(StatusCode::BAD_REQUEST);
    };
    let audited = path.clone();
    match tokio::task::spawn_blocking(move || provider.set_mode(area, &path, mode, user)).await {
        Ok(Ok(())) => {
            audit_change(&state, user, area, &audited, AuditOutcome::Success);
            let mut response = StatusCode::NO_CONTENT.into_response();
            secure_headers(&mut response);
            response
        }
        Ok(Err(error)) => {
            audit_change(&state, user, area, &audited, AuditOutcome::Failure);
            fail(error)
        }
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rumahl_and_internal_paths() {
        let home = |username: Option<&str>, relative: &str| {
            Some(PathTarget::Home {
                username: username.map(str::to_owned),
                relative: relative.to_owned(),
            })
        };
        // Legacy aliases stay readable, but canonical OS paths are /user/...
        assert_eq!(parse_path("/"), Some(PathTarget::Root));
        assert_eq!(parse_path("/user"), Some(PathTarget::Users));
        assert_eq!(parse_path("/user/"), Some(PathTarget::Users));
        assert_eq!(
            parse_path("/user/shared/"),
            Some(PathTarget::Shared {
                relative: String::new()
            })
        );
        assert_eq!(
            parse_path("/user/shared/team/plan.txt"),
            Some(PathTarget::Shared {
                relative: "team/plan.txt".to_owned()
            })
        );
        assert_eq!(parse_path("rumahl://home"), home(None, ""));
        assert_eq!(
            parse_path("rumahl://home/Documents/notes.txt"),
            home(None, "Documents/notes.txt")
        );
        assert_eq!(
            parse_path("RUMAHL://Home/Documents"),
            home(None, "Documents")
        );
        assert_eq!(
            parse_path("rumahl://home//Documents/./x/"),
            home(None, "Documents/x")
        );
        assert_eq!(
            parse_path("/user/alice/Documents/notes.txt"),
            home(Some("alice"), "Documents/notes.txt")
        );
        assert_eq!(parse_path("/user/alice"), home(Some("alice"), ""));
        assert_eq!(
            parse_path("/user/alice/Desktop"),
            Some(PathTarget::Desktop {
                username: Some("alice".to_owned())
            })
        );
        // Lowercase "desktop" stays accepted as a legacy alias and normalizes
        // to the canonical capitalized folder.
        assert_eq!(
            parse_path("/user/alice/desktop"),
            Some(PathTarget::Desktop {
                username: Some("alice".to_owned())
            })
        );
        assert_eq!(
            parse_path("/user/alice/desktop/Projects"),
            home(Some("alice"), "Desktop/Projects")
        );
        assert_eq!(
            parse_path("/user/alice/Desktop/Projects"),
            home(Some("alice"), "Desktop/Projects")
        );
        assert_eq!(parse_path("/home/alice"), home(Some("alice"), ""));
        assert_eq!(
            parse_path("/apps/com.example.notes/data"),
            Some(PathTarget::Host {
                area: HostArea::Apps,
                relative: "com.example.notes/data".to_owned()
            })
        );
        assert_eq!(
            parse_path("/system/etc/hosts"),
            Some(PathTarget::Host {
                area: HostArea::System,
                relative: "etc/hosts".to_owned()
            })
        );
        assert_eq!(
            parse_path("rumahl://desktop"),
            Some(PathTarget::Desktop { username: None })
        );
        for invalid in [
            "rumahl://desktop/Documents",
            "rumahl://home/../etc",
            "/user/alice/../etc",
            "/user/alice/Documents/..",
            "rumahl://home\\Documents",
            "/user/alice\\Documents",
            "rumahl://home/Documents\0",
            "/home",
            "/home/",
            "/etc/passwd",
            "/apps/../secret",
            "C:\\Users\\alice",
            "home/Documents",
            "rumahl://root/etc",
            "rumahl://",
            "https://example.test/home",
        ] {
            assert_eq!(parse_path(invalid), None, "{invalid}");
        }
    }
}
