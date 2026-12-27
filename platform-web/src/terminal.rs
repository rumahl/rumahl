//! An authenticated browser terminal. Only the operator can enable host mode.
use std::{
    collections::HashMap,
    path::PathBuf,
    process::Stdio,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

use axum::{
    Router,
    extract::{
        DefaultBodyLimit, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use rumahl_core::{BrowserProfileId, UserId};
use serde::Deserialize;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    process::Command,
};
use zeroize::Zeroizing;

use crate::{
    GatewayState,
    backend::ShellIdentity,
    preferences::{error, profile},
    server::{authenticate, credential, recovery_cookie},
};

const PTY: &str = include_str!("terminal_pty.py");
const CLI: &str = include_str!("terminal_cli.py");
const OS_VERSION: &str = "1.0";
static PTY_PROGRAM: LazyLock<String> = LazyLock::new(|| {
    let cli = serde_json::to_string(CLI).expect("terminal CLI source");
    format!("RUMAHL_CLI_SOURCE = {cli}\n{PTY}")
});
static ACTIVE: LazyLock<Mutex<HashMap<UserId, usize>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

struct Reservation(UserId);
impl Reservation {
    fn acquire(user: UserId) -> Option<Self> {
        let mut active = ACTIVE.lock().ok()?;
        if active.values().sum::<usize>() >= 12 || active.get(&user).copied().unwrap_or(0) >= 6 {
            return None;
        }
        *active.entry(user).or_default() += 1;
        Some(Self(user))
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        if let Ok(mut active) = ACTIVE.lock()
            && let Some(count) = active.get_mut(&self.0)
        {
            *count -= 1;
            if *count == 0 {
                active.remove(&self.0);
            }
        }
    }
}

pub(crate) fn routes() -> Router<Arc<GatewayState>> {
    Router::new()
        .route("/api/v1/shell/terminal", get(settings).put(save))
        .route("/api/v1/shell/terminal/session", get(session))
        .layer(DefaultBodyLimit::max(1024))
}

fn keep_path(state: &GatewayState, user: UserId, device: BrowserProfileId) -> Option<PathBuf> {
    Some(
        state
            .state_dir
            .as_ref()?
            .join("terminal-access")
            .join(user.to_string())
            .join(device.to_string()),
    )
}
fn kept(path: Option<&PathBuf>) -> bool {
    path.is_some_and(|path| path.is_file())
}
async fn developer(
    state: &GatewayState,
    user: UserId,
    device: BrowserProfileId,
) -> Result<bool, StatusCode> {
    let store = state
        .os_mode
        .clone()
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    tokio::task::spawn_blocking(move || {
        store
            .load(user, device)
            .map(|value| value.effective_mode().policy().can_open_terminal())
    })
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}
async fn admin(state: &GatewayState, user: UserId) -> bool {
    let Some(admin) = state.admin.clone() else {
        return false;
    };
    tokio::task::spawn_blocking(move || admin.role(user).is_ok_and(|role| role.is_administrator()))
        .await
        .unwrap_or(false)
}
fn host_enabled() -> bool {
    std::env::var("RUMAHL_TERMINAL_HOST").as_deref() == Ok("1")
        && std::fs::read_to_string("/proc/self/status").is_ok_and(|status| {
            status
                .lines()
                .find_map(|line| line.strip_prefix("Uid:"))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|uid| uid.parse::<u32>().ok())
                .is_some_and(|uid| uid != 0)
        })
}
fn valid_label(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}
async fn account_username(state: &Arc<GatewayState>, user: UserId) -> String {
    let Some(files) = state.host_files.clone() else {
        return "rumahl".to_owned();
    };
    match tokio::task::spawn_blocking(move || files.username(user)).await {
        Ok(Ok(name)) if valid_label(&name) => name,
        _ => "rumahl".to_owned(),
    }
}
fn host_machine() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|name| name.trim().to_owned())
        .filter(|name| valid_label(name))
        .unwrap_or_else(|| "rumahl".to_owned())
}
fn account_shell_enabled() -> bool {
    std::env::var("RUMAHL_TERMINAL_ACCOUNT_SHELL").as_deref() == Ok("1")
}

async fn open_account_terminal(account: &str) -> Result<tokio::net::UnixStream, ()> {
    let username = account.to_owned();
    let response = tokio::task::spawn_blocking(move || {
        crate::host_config::request(&serde_json::json!({
            "op": "terminal-open",
            "username": username,
        }))
    })
    .await
    .map_err(|_| ())?
    .map_err(|_| ())?;
    if response.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
        return Err(());
    }
    let path = response
        .get("socket")
        .and_then(serde_json::Value::as_str)
        .ok_or(())?;
    if !path.starts_with("/run/rumahl-host-config/terminal/") || !path.ends_with(".sock") {
        return Err(());
    }
    for _ in 0..40 {
        if let Ok(stream) = tokio::net::UnixStream::connect(path).await {
            return Ok(stream);
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    Err(())
}

async fn open_root_terminal() -> Result<tokio::net::UnixStream, ()> {
    let response = tokio::task::spawn_blocking(|| {
        crate::host_config::request(&serde_json::json!({
            "op": "root-terminal-open",
        }))
    })
    .await
    .map_err(|_| ())?
    .map_err(|_| ())?;
    if response.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
        return Err(());
    }
    let path = response
        .get("socket")
        .and_then(serde_json::Value::as_str)
        .ok_or(())?;
    if !path.starts_with("/run/rumahl-host-config/terminal/") || !path.ends_with(".sock") {
        return Err(());
    }
    for _ in 0..40 {
        if let Ok(stream) = tokio::net::UnixStream::connect(path).await {
            return Ok(stream);
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    Err(())
}

/// Root shell for the boot Recovery Environment only. This route is refused
/// on a normal boot even with a valid recovery password, so full root access
/// is available exclusively via the dedicated GRUB recovery entry.
pub(crate) async fn recovery_session(
    State(state): State<Arc<GatewayState>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    if !crate::recovery_tools::recovery_boot() {
        return error(StatusCode::FORBIDDEN);
    }
    let Some(auth) = state.recovery_auth.clone() else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let Some(token) = recovery_cookie(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let authenticate_auth = auth.clone();
    let authenticate_token = token.clone();
    let valid =
        tokio::task::spawn_blocking(move || authenticate_auth.verify_session(&authenticate_token))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(false);
    if !valid {
        return error(StatusCode::UNAUTHORIZED);
    }
    let Ok(stream) = open_root_terminal().await else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    upgrade
        .max_message_size(65536)
        .max_frame_size(65536)
        .on_upgrade(move |socket| drive_recovery_terminal(socket, stream, auth, token))
        .into_response()
}

async fn drive_recovery_terminal(
    mut socket: WebSocket,
    stream: tokio::net::UnixStream,
    auth: Arc<crate::RecoveryAuth>,
    token: String,
) {
    let (mut output, mut input) = stream.into_split();
    let mut buffer = [0u8; 16384];
    let mut recheck = tokio::time::interval(Duration::from_secs(5));
    recheck.tick().await;
    let end = tokio::time::sleep(Duration::from_secs(1800));
    tokio::pin!(end);
    loop {
        tokio::select! {
            _ = &mut end => break,
            _ = recheck.tick() => {
                let auth = auth.clone();
                let token = token.clone();
                let valid = tokio::task::spawn_blocking(move || auth.verify_session(&token))
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or(false);
                if !valid || !crate::recovery_tools::recovery_boot() {
                    break;
                }
            }
            read = output.read(&mut buffer) => {
                let Ok(length) = read else { break; };
                if length == 0 { break; }
                if !matches!(
                    tokio::time::timeout(
                        Duration::from_secs(5),
                        socket.send(Message::Binary(buffer[..length].to_vec().into()))
                    ).await,
                    Ok(Ok(()))
                ) { break; }
            }
            message = socket.recv() => {
                let (kind, data) = match message {
                    Some(Ok(Message::Binary(bytes))) => (0, bytes.to_vec()),
                    Some(Ok(Message::Text(text))) => {
                        let Ok(size) = serde_json::from_str::<Size>(&text) else { continue; };
                        let rows = size.rows.clamp(2, 300).to_be_bytes();
                        let cols = size.cols.clamp(2, 400).to_be_bytes();
                        (1, [rows, cols].concat())
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    _ => break,
                };
                let mut frame = vec![kind];
                frame.extend((data.len() as u32).to_be_bytes());
                frame.extend(data);
                if !matches!(
                    tokio::time::timeout(Duration::from_secs(5), input.write_all(&frame)).await,
                    Ok(Ok(()))
                ) { break; }
            }
        }
    }
}

fn native_home(account: &str) -> PathBuf {
    if valid_label(account) {
        let home = PathBuf::from("/user").join(account);
        if home.is_dir() {
            return home;
        }
    }
    PathBuf::from("/tmp")
}
fn image() -> Option<String> {
    if account_shell_enabled() {
        return None;
    }
    let image = std::env::var("RUMAHL_TERMINAL_IMAGE").ok()?;
    (!image.is_empty()
        && !image.starts_with('-')
        && image
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/.:_-@".contains(&c)))
    .then_some(image)
}
fn json(value: serde_json::Value) -> Response {
    let mut response = axum::Json(value).into_response();
    crate::server::secure_headers(&mut response);
    response
}

async fn settings(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let user = match crate::preferences::user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let Some(device) = profile(&query) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let is_developer = match developer(&state, user, device).await {
        Ok(value) => value,
        Err(status) => return error(status),
    };
    let native =
        is_developer && host_enabled() && (account_shell_enabled() || admin(&state, user).await);
    json(serde_json::json!({
        "keep": kept(keep_path(&state, user, device).as_ref()),
        "sandbox": image().is_some(),
        "native": native
    }))
}
#[derive(Deserialize)]
struct Keep {
    keep: bool,
}
async fn save(
    State(state): State<Arc<GatewayState>>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    axum::Json(body): axum::Json<Keep>,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let user = match crate::preferences::user(&state, &headers).await {
        Ok(user) => user,
        Err(response) => return response,
    };
    let Some(device) = profile(&query) else {
        return error(StatusCode::BAD_REQUEST);
    };
    if body.keep && !developer(&state, user, device).await.unwrap_or(false) {
        return error(StatusCode::FORBIDDEN);
    }
    let Some(path) = keep_path(&state, user, device) else {
        return error(StatusCode::SERVICE_UNAVAILABLE);
    };
    let written = tokio::task::spawn_blocking(move || {
        if body.keep {
            std::fs::create_dir_all(path.parent().expect("terminal access directory"))?;
            std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(path)?;
        } else if let Err(cause) = std::fs::remove_file(path)
            && cause.kind() != std::io::ErrorKind::NotFound
        {
            return Err(cause);
        }
        Ok(())
    })
    .await;
    if matches!(written, Ok(Ok(()))) {
        StatusCode::NO_CONTENT.into_response()
    } else {
        error(StatusCode::SERVICE_UNAVAILABLE)
    }
}

fn audit_native(state: &GatewayState, user: UserId, outcome: rumahl_core::AuditOutcome) {
    use rumahl_core::{AuditAction, AuditActor, NewAuditEvent, UnixTimestamp};
    let Some(log) = state.audit.as_ref() else {
        return;
    };
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    if let Ok(event) = NewAuditEvent::new(
        UnixTimestamp::from_seconds(at),
        AuditActor::User(user),
        AuditAction::CapabilityInvoked,
        outcome,
    )
    .with_target("terminal.native")
    {
        let _ = log.record(event);
    }
}

async fn allowed(
    state: &GatewayState,
    identity: ShellIdentity,
    device: BrowserProfileId,
    native: bool,
) -> bool {
    if crate::recovery_settings::load(state.state_dir.as_deref()).safe_mode {
        return false;
    }
    let Ok(is_developer) = developer(state, identity.user_id, device).await else {
        return false;
    };
    if native {
        return is_developer
            && host_enabled()
            && (account_shell_enabled() || admin(state, identity.user_id).await);
    }
    is_developer || kept(keep_path(state, identity.user_id, device).as_ref())
}

async fn session(
    State(state): State<Arc<GatewayState>>,
    Query(mut query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if !state.config.accepts_origin(&headers) {
        return error(StatusCode::FORBIDDEN);
    }
    let Some(kind) = query.remove("kind") else {
        return error(StatusCode::BAD_REQUEST);
    };
    let native = match kind.as_str() {
        "native" => true,
        "sandbox" => false,
        _ => return error(StatusCode::BAD_REQUEST),
    };
    let Some(device) = profile(&query) else {
        return error(StatusCode::BAD_REQUEST);
    };
    let Ok(token) = credential(&headers) else {
        return error(StatusCode::UNAUTHORIZED);
    };
    let Ok(identity) = authenticate(&state, &token).await else {
        return error(StatusCode::UNAUTHORIZED);
    };
    if !allowed(&state, identity, device, native).await {
        return error(StatusCode::FORBIDDEN);
    }
    let sandbox_image = if native {
        None
    } else {
        let Some(image) = image() else {
            return error(StatusCode::SERVICE_UNAVAILABLE);
        };
        Some(image)
    };
    let Some(reservation) = Reservation::acquire(identity.user_id) else {
        return error(StatusCode::TOO_MANY_REQUESTS);
    };
    upgrade
        .max_message_size(65536)
        .max_frame_size(65536)
        .on_upgrade(move |socket| async move {
            let _reservation = reservation;
            // The browser session is already authenticated (and native access
            // additionally verified as developer/admin above). Opening a
            // terminal tab must not ask for the OS password a second time.
            drive(socket, state, token, identity, device, sandbox_image).await;
        })
        .into_response()
}

#[derive(Deserialize)]
struct Size {
    rows: u16,
    cols: u16,
}

async fn drive(
    mut socket: WebSocket,
    state: Arc<GatewayState>,
    token: Zeroizing<String>,
    identity: ShellIdentity,
    device: BrowserProfileId,
    sandbox_image: Option<String>,
) {
    let name = format!("rumahl-terminal-{}", uuid::Uuid::from_bytes(rand::random()));
    let native = sandbox_image.is_none();
    let account = account_username(&state, identity.user_id).await;
    if native && account_shell_enabled() {
        match open_account_terminal(&account).await {
            Ok(stream) => {
                audit_native(&state, identity.user_id, rumahl_core::AuditOutcome::Success);
                let (mut output, mut input) = stream.into_split();
                bridge(
                    &mut socket,
                    &state,
                    &token,
                    identity,
                    device,
                    native,
                    &mut input,
                    &mut output,
                )
                .await;
                return;
            }
            Err(()) => {
                let _ = socket.send(Message::Text("unavailable".into())).await;
                return;
            }
        }
    }
    let machine = if native {
        host_machine()
    } else {
        "rumahl".to_owned()
    };
    let docker = std::env::var_os("RUMAHL_TERMINAL_DOCKER").unwrap_or_else(|| "docker".into());
    let mut command;
    if let Some(image) = sandbox_image {
        let user_env = format!("--env=RUMAHL_USER={account}");
        let machine_env = format!("--env=RUMAHL_MACHINE={machine}");
        command = Command::new(&docker);
        command.args([
            "run",
            "--rm",
            "-i",
            "--name",
            &name,
            "--hostname",
            &machine,
            "--pull=never",
            "--network=none",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--read-only",
            "--memory=128m",
            "--pids-limit=64",
            "--cpus=1",
            "--user=1000:1000",
            "--tmpfs=/tmp:rw,nosuid,nodev,size=32m,mode=1777",
            "--tmpfs=/opt/rumahl/bin:rw,exec,nosuid,nodev,size=1m,mode=1777",
            "--env=HOME=/tmp",
            "--env=RUMAHL_CLI_ROOT=/opt/rumahl/bin",
            "--env=TERM=xterm-256color",
            "--env=RUMAHL_SHELL=bash",
            "--env=RUMAHL_TERMINAL_KIND=sandbox",
            &format!("--env=RUMAHL_OS_VERSION={OS_VERSION}"),
            &user_env,
            &machine_env,
            "--entrypoint=/usr/bin/python3",
            &image,
            "-c",
            PTY_PROGRAM.as_str(),
        ]);
    } else {
        let program = format!(
            "import os; assert os.geteuid() != 0\n{}",
            PTY_PROGRAM.as_str()
        );
        command = Command::new("/usr/bin/python3");
        command
            .env_clear()
            .env("PATH", "/usr/local/bin:/usr/bin:/bin")
            .env("HOME", native_home(&account))
            .env("USER", &account)
            .env("LOGNAME", &account)
            .env("LANG", "C.UTF-8")
            .env("TERM", "xterm-256color")
            .env("RUMAHL_USER", &account)
            .env("RUMAHL_MACHINE", &machine)
            .env("RUMAHL_OS_VERSION", OS_VERSION)
            .env("RUMAHL_TERMINAL_KIND", "native")
            .args(["-c", &program]);
    }

    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let Ok(mut process) = command.spawn() else {
        let _ = socket.send(Message::Text("unavailable".into())).await;
        return;
    };
    if native {
        audit_native(&state, identity.user_id, rumahl_core::AuditOutcome::Success);
    }
    let Some(mut input) = process.stdin.take() else {
        return;
    };
    let Some(mut output) = process.stdout.take() else {
        return;
    };
    bridge(
        &mut socket,
        &state,
        &token,
        identity,
        device,
        native,
        &mut input,
        &mut output,
    )
    .await;
    drop(input);
    if tokio::time::timeout(Duration::from_secs(2), process.wait())
        .await
        .is_err()
    {
        let _ = process.kill().await;
    }
    if !native {
        let mut cleanup = Command::new(&docker);
        cleanup
            .args(["rm", "-f", &name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let _ = tokio::time::timeout(Duration::from_secs(10), cleanup.status()).await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn bridge<W, R>(
    socket: &mut WebSocket,
    state: &Arc<GatewayState>,
    token: &Zeroizing<String>,
    identity: ShellIdentity,
    device: BrowserProfileId,
    native: bool,
    input: &mut W,
    output: &mut R,
) where
    W: AsyncWrite + Unpin + ?Sized,
    R: AsyncRead + Unpin + ?Sized,
{
    let mut buffer = [0; 16384];
    let mut recheck = tokio::time::interval(Duration::from_secs(4));
    let end = tokio::time::sleep(Duration::from_secs(1800));
    tokio::pin!(end);
    loop {
        tokio::select! {
            _ = &mut end => break,
            _ = recheck.tick() => {
                if authenticate(state, token).await.ok() != Some(identity)
                    || !allowed(state, identity, device, native).await { break; }
            }
            read = output.read(&mut buffer) => {
                let Ok(length) = read else { break; };
                if length == 0 { break; }
                if !matches!(tokio::time::timeout(Duration::from_secs(5), socket.send(Message::Binary(buffer[..length].to_vec().into()))).await, Ok(Ok(()))) { break; }
            }
            message = socket.recv() => {
                let (kind, data) = match message {
                    Some(Ok(Message::Binary(bytes))) => (0, bytes.to_vec()),
                    Some(Ok(Message::Text(text))) => {
                        let Ok(size) = serde_json::from_str::<Size>(&text) else { continue; };
                        let rows = size.rows.clamp(2, 300).to_be_bytes();
                        let cols = size.cols.clamp(2, 400).to_be_bytes();
                        (1, [rows, cols].concat())
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    _ => break,
                };
                let mut frame = vec![kind];
                frame.extend((data.len() as u32).to_be_bytes());
                frame.extend(data);
                if !matches!(tokio::time::timeout(Duration::from_secs(5), input.write_all(&frame)).await, Ok(Ok(()))) { break; }
            }
        }
    }
}
