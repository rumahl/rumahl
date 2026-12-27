//! Local rumahl OS CLI control socket (`rml install`, `rml list`, ...).
//!
//! The socket is reachable by local accounts; authentication uses kernel
//! SO_PEERCRED and maps the Linux UID to the active rumahl OS account. Commands
//! run through the same AppAccess/AppOperationManager pipeline as the web
//! Store, so CLI actions are real OS operations with progress and audit.

use base64::Engine as _;
use rumahl_core::{
    AccountStateRepository, AccountUsername, AuditAction, AuditActor, AuditLog, AuditOutcome,
    NewAuditEvent, SessionId, UnixTimestamp, UserId,
};
use rumahl_persistence_sqlite::SqliteAccountStateRepository;
use rumahl_platform_web::{
    AppAccess, AppAccessError, AppOperationFailure, AppOperationKind, AppOperationManager,
    AppProgressReporter, PackageUploadFile, RuntimeAction, ShellIdentity, imported_result,
};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const MAX_REQUEST: u64 = 64 * 1024 * 1024 + 65_536;

#[derive(Clone)]
pub struct CliContext {
    pub accounts: PathBuf,
    pub apps: Arc<AppAccess>,
    pub operations: Arc<AppOperationManager>,
    pub audit: Arc<dyn AuditLog>,
}

fn peer_uid(stream: &UnixStream) -> std::io::Result<u32> {
    let mut credentials = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // Safety: getsockopt writes one ucred into the buffer.
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut credentials as *mut _ as *mut libc::c_void,
            &mut length,
        )
    };
    if result != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(credentials.uid)
}

fn uid_username(uid: u32) -> Option<String> {
    let text = std::fs::read_to_string("/etc/passwd").ok()?;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() >= 3 && fields[2].parse::<u32>().ok() == Some(uid) && !fields[0].is_empty()
        {
            return Some(fields[0].to_owned());
        }
    }
    None
}

fn identity_for_connection(
    context: &CliContext,
    stream: &UnixStream,
) -> Result<ShellIdentity, String> {
    let uid = peer_uid(stream).map_err(|_| "authentication-failed".to_owned())?;
    if uid < 1000 {
        return Err("permission-denied".to_owned());
    }
    let username = uid_username(uid).ok_or_else(|| "permission-denied".to_owned())?;
    let parsed = AccountUsername::parse(&username).map_err(|_| "permission-denied".to_owned())?;
    let state = SqliteAccountStateRepository::open(&context.accounts)
        .and_then(|repository| repository.load())
        .map_err(|_| "account-state-unavailable".to_owned())?;
    let account = state
        .accounts()
        .get_by_username(&parsed)
        .ok_or_else(|| "permission-denied".to_owned())?;
    if !account.can_authenticate() {
        return Err("account-disabled".to_owned());
    }
    let identity = ShellIdentity {
        user_id: *account.user_id(),
        session_id: SessionId::new(),
    };
    if !context.apps.register_local_session(identity) {
        return Err("permission-denied".to_owned());
    }
    Ok(identity)
}

fn audit(
    context: &CliContext,
    user: UserId,
    action: AuditAction,
    outcome: AuditOutcome,
    target: Option<&str>,
) {
    let at = UnixTimestamp::now().unwrap_or_else(|_| UnixTimestamp::from_seconds(0));
    let base = || NewAuditEvent::new(at, AuditActor::User(user), action, outcome);
    let event = match target {
        Some(target) => base()
            .with_target(target.to_owned())
            .unwrap_or_else(|_| base()),
        None => base(),
    };
    let _ = context.audit.record(event);
}

fn failure_target(app_id: &str, error: &AppAccessError) -> String {
    let failure = AppOperationFailure::from_access_error(error.clone());
    let reason = match failure.detail {
        Some(detail) => format!("{}: {detail}", failure.code),
        None => failure.code,
    };
    let mut target = format!("{app_id} · {reason}");
    while target.len() > rumahl_core::MAX_TARGET_BYTES {
        target.pop();
    }
    target
}

fn failure_json(error: AppAccessError) -> Value {
    let failure = AppOperationFailure::from_access_error(error);
    json!({
        "event": "error",
        "code": failure.code,
        "detail": failure.detail,
        "retryable": failure.retryable,
    })
}

fn error_line(code: &str, detail: Option<&str>) -> Value {
    json!({ "event": "error", "code": code, "detail": detail, "retryable": false })
}

fn send_line(stream: &mut UnixStream, value: &Value) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(value).unwrap_or_default();
    line.push(b'\n');
    stream.write_all(&line)?;
    stream.flush()
}

fn find_app(
    context: &CliContext,
    identity: ShellIdentity,
    target: &str,
) -> Result<rumahl_platform_web::CatalogApp, AppAccessError> {
    let catalog = context.apps.catalog(identity)?;
    catalog
        .into_iter()
        .find(|app| app.id.eq_ignore_ascii_case(target) || app.title.eq_ignore_ascii_case(target))
        .ok_or(AppAccessError::Denied)
}

fn wait_operation(
    context: &CliContext,
    stream: &mut UnixStream,
    owner: UserId,
    operation_id: &str,
) -> std::io::Result<()> {
    let mut last = (String::new(), u8::MAX, Option::<String>::None);
    loop {
        thread::sleep(Duration::from_millis(150));
        let Some(snapshot) = context.operations.get(owner, operation_id) else {
            return send_line(
                stream,
                &error_line("operation-not-found", Some(operation_id)),
            );
        };
        let key = (
            snapshot.stage.as_str().to_owned(),
            snapshot.progress,
            snapshot.detail.clone(),
        );
        if key != last
            && matches!(
                snapshot.state,
                rumahl_platform_web::AppOperationState::Running
            )
        {
            send_line(
                stream,
                &json!({
                    "event": "progress",
                    "stage": snapshot.stage.as_str(),
                    "progress": snapshot.progress,
                    "detail": snapshot.detail,
                }),
            )?;
            last = key;
        }
        match snapshot.state {
            rumahl_platform_web::AppOperationState::Running => continue,
            rumahl_platform_web::AppOperationState::Succeeded => {
                return send_line(
                    stream,
                    &json!({
                        "event": "result",
                        "operationId": snapshot.id,
                        "result": snapshot.result,
                    }),
                );
            }
            rumahl_platform_web::AppOperationState::Failed => {
                let failure = snapshot.error;
                return send_line(
                    stream,
                    &json!({
                        "event": "error",
                        "operationId": snapshot.id,
                        "code": failure.as_ref().map(|f| f.code.clone()).unwrap_or_else(|| "operation-failed".to_owned()),
                        "detail": failure.as_ref().and_then(|f| f.detail.clone()),
                        "retryable": failure.as_ref().is_some_and(|f| f.retryable),
                    }),
                );
            }
        }
    }
}

fn handle(context: &CliContext, stream: &mut UnixStream) -> Result<(), String> {
    let identity = identity_for_connection(context, stream)?;
    let result = handle_authenticated(context, stream, identity);
    context.apps.end_local_session(identity.session_id);
    result
}

fn handle_authenticated(
    context: &CliContext,
    stream: &mut UnixStream,
    identity: ShellIdentity,
) -> Result<(), String> {
    let mut reader = BufReader::new(
        stream
            .try_clone()
            .map_err(|_| "communication-failed".to_owned())?,
    );
    let mut line = String::new();
    (&mut reader)
        .take(MAX_REQUEST)
        .read_line(&mut line)
        .map_err(|_| "communication-failed".to_owned())?;
    if line.len() as u64 >= MAX_REQUEST {
        let _ = send_line(stream, &error_line("request-too-large", None));
        return Ok(());
    }
    let request: Value = serde_json::from_str(&line).map_err(|_| "invalid-request".to_owned())?;
    let command = request.get("command").and_then(Value::as_str).unwrap_or("");
    let owner = identity.user_id;
    match command {
        "list" => {
            let apps = context.apps.catalog(identity).map_err(|error| {
                let _ = send_line(stream, &failure_json(error));
                "reported".to_owned()
            })?;
            let apps: Vec<Value> = apps
                .into_iter()
                .map(|app| {
                    json!({
                        "id": app.id,
                        "installationId": app.installation_id.to_string(),
                        "title": app.title,
                        "version": app.version,
                        "runtime": app.runtime,
                        "lifecycle": app.lifecycle,
                        "system": app.system,
                    })
                })
                .collect();
            let _ = send_line(stream, &json!({ "event": "result", "apps": apps }));
        }
        "install" | "update" => {
            let files = request
                .get("files")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if files.is_empty() || files.len() > 2048 {
                let _ = send_line(stream, &error_line("invalid-package", None));
                return Ok(());
            }
            let mut upload = Vec::with_capacity(files.len());
            for file in files {
                let Some(path) = file.get("path").and_then(Value::as_str) else {
                    let _ = send_line(stream, &error_line("invalid-package", None));
                    return Ok(());
                };
                let Some(content) = file.get("content").and_then(Value::as_str) else {
                    let _ = send_line(stream, &error_line("invalid-package", None));
                    return Ok(());
                };
                if path.is_empty()
                    || path.len() > 1024
                    || path
                        .split('/')
                        .any(|segment| segment.is_empty() || segment == "." || segment == "..")
                {
                    let _ = send_line(stream, &error_line("invalid-package", None));
                    return Ok(());
                }
                let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(content) else {
                    let _ = send_line(stream, &error_line("invalid-package", None));
                    return Ok(());
                };
                upload.push(PackageUploadFile {
                    path: path.to_owned(),
                    bytes,
                });
            }
            let allow_unsigned = request
                .get("allowUnsigned")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let app_id = request
                .get("appId")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let title = request
                .get("title")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let operation_kind = if command == "update" {
                AppOperationKind::Update
            } else {
                AppOperationKind::Install
            };
            let apps = context.apps.clone();
            let audit_context = context.clone();
            let audit_id = app_id.clone();
            let started =
                context
                    .operations
                    .start(owner, app_id, title, operation_kind, move |reporter| {
                        let progress: AppProgressReporter =
                            Arc::new(move |update| reporter.update(update));
                        match apps.import_package_with_progress(
                            identity,
                            upload.clone(),
                            allow_unsigned,
                            Some(progress),
                        ) {
                            Ok(app) => {
                                let at = UnixTimestamp::now()
                                    .unwrap_or_else(|_| UnixTimestamp::from_seconds(0));
                                let base = || {
                                    NewAuditEvent::new(
                                        at,
                                        AuditActor::User(owner),
                                        AuditAction::AppInstalled,
                                        AuditOutcome::Success,
                                    )
                                };
                                let event = base()
                                    .with_target(app.id.clone())
                                    .unwrap_or_else(|_| base());
                                let _ = audit_context.audit.record(event);
                                Ok(Some(imported_result(&app)))
                            }
                            Err(error) => {
                                let target =
                                    failure_target(audit_id.as_deref().unwrap_or("app"), &error);
                                audit(
                                    &audit_context,
                                    owner,
                                    AuditAction::AppInstalled,
                                    AuditOutcome::Failure,
                                    Some(&target),
                                );
                                Err(error)
                            }
                        }
                    });
            match started {
                Ok(snapshot) => {
                    audit(
                        context,
                        owner,
                        AuditAction::AppOperationStarted,
                        AuditOutcome::Success,
                        snapshot.app_id.as_deref().or(Some("app")),
                    );
                    let _ = wait_operation(context, stream, owner, &snapshot.id);
                }
                Err(error) => {
                    let _ = send_line(stream, &failure_json(error));
                }
            }
        }
        "uninstall" => {
            let target = request.get("target").and_then(Value::as_str).unwrap_or("");
            match find_app(context, identity, target) {
                Ok(app) => {
                    let apps = context.apps.clone();
                    let with_cascade = request
                        .get("cascade")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let audit_context = context.clone();
                    let audit_id = app.id.clone();
                    let id = app.id.clone();
                    let installation = app.installation_id.to_string();
                    let started = context.operations.start(
                        owner,
                        Some(app.id.clone()),
                        Some(app.title.clone()),
                        AppOperationKind::Uninstall,
                        move |_reporter| match if with_cascade {
                            apps.uninstall_cascade(identity, &id, &installation)
                        } else {
                            apps.uninstall(identity, &id, &installation)
                        } {
                            Ok(()) => {
                                audit(
                                    &audit_context,
                                    owner,
                                    AuditAction::AppUninstalled,
                                    AuditOutcome::Success,
                                    Some(&audit_id),
                                );
                                Ok(Some(json!({ "id": audit_id })))
                            }
                            Err(error) => {
                                let target = failure_target(&audit_id, &error);
                                audit(
                                    &audit_context,
                                    owner,
                                    AuditAction::AppUninstalled,
                                    AuditOutcome::Failure,
                                    Some(&target),
                                );
                                Err(error)
                            }
                        },
                    );
                    match started {
                        Ok(snapshot) => {
                            audit(
                                context,
                                owner,
                                AuditAction::AppOperationStarted,
                                AuditOutcome::Success,
                                snapshot.app_id.as_deref(),
                            );
                            let _ = wait_operation(context, stream, owner, &snapshot.id);
                        }
                        Err(error) => {
                            let _ = send_line(stream, &failure_json(error));
                        }
                    }
                }
                Err(error) => {
                    let _ = send_line(stream, &failure_json(error));
                }
            }
        }
        "start" | "stop" => {
            let target = request.get("target").and_then(Value::as_str).unwrap_or("");
            match find_app(context, identity, target) {
                Ok(app) => {
                    let starting = command == "start";
                    let action = if starting {
                        RuntimeAction::Start
                    } else {
                        RuntimeAction::Stop
                    };
                    let apps = context.apps.clone();
                    let audit_context = context.clone();
                    let audit_id = app.id.clone();
                    let id = app.id.clone();
                    let installation = app.installation_id.to_string();
                    let started = context.operations.start(
                        owner,
                        Some(app.id.clone()),
                        Some(app.title.clone()),
                        if starting {
                            AppOperationKind::Start
                        } else {
                            AppOperationKind::Stop
                        },
                        move |reporter| {
                            let progress: AppProgressReporter =
                                Arc::new(move |update| reporter.update(update));
                            match apps.runtime_with_progress(
                                identity,
                                &id,
                                &installation,
                                action,
                                progress,
                            ) {
                                Ok(state) => {
                                    audit(
                                        &audit_context,
                                        owner,
                                        if starting {
                                            AuditAction::AppRuntimeStarted
                                        } else {
                                            AuditAction::AppRuntimeStopped
                                        },
                                        AuditOutcome::Success,
                                        Some(&audit_id),
                                    );
                                    Ok(Some(json!({ "id": audit_id, "state": state.as_str() })))
                                }
                                Err(error) => {
                                    let target = failure_target(&audit_id, &error);
                                    audit(
                                        &audit_context,
                                        owner,
                                        if starting {
                                            AuditAction::AppRuntimeStarted
                                        } else {
                                            AuditAction::AppRuntimeStopped
                                        },
                                        AuditOutcome::Failure,
                                        Some(&target),
                                    );
                                    Err(error)
                                }
                            }
                        },
                    );
                    match started {
                        Ok(snapshot) => {
                            audit(
                                context,
                                owner,
                                AuditAction::AppOperationStarted,
                                AuditOutcome::Success,
                                snapshot.app_id.as_deref(),
                            );
                            let _ = wait_operation(context, stream, owner, &snapshot.id);
                        }
                        Err(error) => {
                            let _ = send_line(stream, &failure_json(error));
                        }
                    }
                }
                Err(error) => {
                    let _ = send_line(stream, &failure_json(error));
                }
            }
        }
        _ => {
            let _ = send_line(stream, &error_line("unknown-command", Some(command)));
        }
    }
    Ok(())
}

fn serve(context: CliContext, mut stream: UnixStream) {
    if let Err(error) = handle(&context, &mut stream)
        && error != "reported"
    {
        let _ = send_line(&mut stream, &error_line(&error, None));
    }
}

/// Starts the local CLI command server in a background thread.
pub fn start(context: CliContext) -> std::io::Result<()> {
    let path = std::env::var_os("RUMAHL_CLI_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/run/rumahl-cli/control.sock"));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
        let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o755));
    }
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666))?;
    thread::Builder::new()
        .name("rumahl-cli-server".to_owned())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let context = context.clone();
                let _ = thread::Builder::new()
                    .name("rumahl-cli-connection".to_owned())
                    .spawn(move || serve(context, stream));
            }
        })?;
    Ok(())
}
