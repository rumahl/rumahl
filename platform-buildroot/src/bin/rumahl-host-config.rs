//! Privileged host configuration broker.
//!
//! Runs as root and owns three device-lifecycle operations that the unprivileged
//! platform service must not perform:
//!
//! - allocate a dynamic app port and write the matching nginx server block,
//! - release it again,
//! - re-sign the device certificate with the current host names and IP SANs.
//!
//! Requests are authenticated with SO_PEERCRED and accept only an installation
//! ID. Paths and commands are fixed in configuration and never come from the
//! client.
use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::io::{self, Read, Write};
use std::net::Ipv4Addr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_REQUEST: usize = 8192;
static SYSTEM_UPDATE_RUNNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[derive(Clone)]
struct Config {
    socket: PathBuf,
    state_dir: PathBuf,
    app_conf_dir: PathBuf,
    ports_file: PathBuf,
    tls_dir: PathBuf,
    ca_dir: PathBuf,
    hosts_file: PathBuf,
    ips_file: PathBuf,
    system_update: PathBuf,
    update_dir: PathBuf,
    apps_root: PathBuf,
    network_dir: PathBuf,
    network_runtime_dir: PathBuf,
    iwd_dir: PathBuf,
    platform_state_dir: PathBuf,
    platform_uid: u32,
    socket_gid: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProxyHeader {
    name: String,
    value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Upstream {
    host: String,
    port: u16,
    proxy_header: Option<ProxyHeader>,
}

fn proxy_header_from_json(
    value: Option<&serde_json::Value>,
) -> Result<Option<ProxyHeader>, &'static str> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let object = value.as_object().ok_or("invalid proxy header")?;
    let name = object
        .get("name")
        .and_then(serde_json::Value::as_str)
        .ok_or("missing proxy header name")?;
    let value = object
        .get("value")
        .and_then(serde_json::Value::as_str)
        .ok_or("missing proxy header value")?;
    if name != "X-Hermes-Session-Token" {
        return Err("unsupported proxy header");
    }
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("invalid proxy header value");
    }
    Ok(Some(ProxyHeader {
        name: name.to_owned(),
        value: value.to_owned(),
    }))
}

#[derive(Default)]
struct State {
    ports: BTreeMap<String, u16>,
    http_ports: BTreeMap<String, u16>,
    upstreams: BTreeMap<String, Upstream>,
    redirect_http_to_https: bool,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rumahl host config failed: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let config = parse_args(std::env::args_os().skip(1))?;
    std::fs::create_dir_all(&config.state_dir)?;
    std::fs::create_dir_all(&config.app_conf_dir)?;
    let state = Arc::new(Mutex::new(load_state(&config)?));
    {
        let mut state = state.lock().map_err(|_| "state lock poisoned")?;
        let mut upgraded = false;
        let installations: Vec<String> = state.ports.keys().cloned().collect();
        for installation in installations {
            if !state.http_ports.contains_key(&installation) {
                let port = allocate_http_port(&config, &state)?;
                state.http_ports.insert(installation, port);
                upgraded = true;
            }
        }
        if upgraded {
            save_state(&config, &state)?;
        }
        write_http_redirect(&config, &state)?;
        write_all_app_confs(&config, &state)?;
        write_ports_file(&config, &state)?;
        write_host_lifecycle(&config, "starting")?;
    }
    if let Err(error) = refresh_tls(&config) {
        eprintln!("host config: TLS refresh skipped: {error}");
    }
    let _ = reload_nginx(&config);
    spawn_host_refresh_watcher(config.clone(), state.clone());

    if let Some(parent) = config.socket.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let _ = std::fs::remove_file(&config.socket);
    let listener = UnixListener::bind(&config.socket)?;
    configure_socket(&config)?;

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                if let Err(error) = serve(&config, &state, stream) {
                    eprintln!("host config: request rejected: {error}");
                }
            }
            Err(error) => eprintln!("host config: accept failed: {error}"),
        }
    }
    Ok(())
}

fn serve_error_response(
    stream: &mut UnixStream,
    error: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let response = serde_json::json!({ "ok": false, "error": error });
    serde_json::to_writer(&mut *stream, &response)?;
    stream.write_all(b"\n")?;
    Ok(())
}

fn serve_io_error_response(
    stream: &mut UnixStream,
    error: &std::io::Error,
) -> Result<(), Box<dyn std::error::Error>> {
    serve_error_response(stream, &format!("settings-save-failed: {error}"))
}

fn serve(
    config: &Config,
    state: &Arc<Mutex<State>>,
    mut stream: UnixStream,
) -> Result<(), Box<dyn std::error::Error>> {
    if peer_uid(&stream)? != config.platform_uid {
        return Err("peer UID mismatch".into());
    }
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;

    let mut request = Vec::new();
    let mut chunk = [0_u8; 1024];
    loop {
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        request.extend_from_slice(&chunk[..read]);
        if request.len() > MAX_REQUEST {
            return Err("request too large".into());
        }
        if chunk[..read].contains(&b'\n') {
            break;
        }
    }
    let text = std::str::from_utf8(&request)?;
    let line = text.lines().next().unwrap_or("");
    let value: serde_json::Value = serde_json::from_str(line)?;
    let operation = value
        .get("op")
        .and_then(|value| value.as_str())
        .unwrap_or("");

    if operation == "system-update-apply" {
        use std::sync::atomic::Ordering;
        if SYSTEM_UPDATE_RUNNING.swap(true, Ordering::AcqRel) {
            let response = serde_json::json!({ "ok": false, "error": "update-in-progress" });
            serde_json::to_writer(&mut stream, &response)?;
            stream.write_all(b"\n")?;
            return Ok(());
        }
        let config = config.clone();
        let worker = std::thread::Builder::new()
            .name("system-update".into())
            .spawn(move || {
                let response = match system_update_apply(&config, &value) {
                    Ok(value) => {
                        let ok = value.get("ok").and_then(serde_json::Value::as_bool) == Some(true);
                        if ok {
                            eprintln!("<6>system-update result=success");
                        } else {
                            eprintln!("<3>system-update result=failure");
                        }
                        value
                    }
                    Err(error) => {
                        eprintln!("<3>system-update result=failure code={}", error.0);
                        serde_json::json!({ "ok": false, "error": error.0, "detail": error.1 })
                    }
                };
                SYSTEM_UPDATE_RUNNING.store(false, Ordering::Release);
                if serde_json::to_writer(&mut stream, &response).is_ok() {
                    let _ = stream.write_all(b"\n");
                }
            });
        if let Err(error) = worker {
            SYSTEM_UPDATE_RUNNING.store(false, Ordering::Release);
            return Err(error.into());
        }
        return Ok(());
    }

    let response = match operation {
        "ports" => {
            let state = state.lock().map_err(|_| "state lock poisoned")?;
            serde_json::json!({ "ok": true, "ports": state.ports, "httpPorts": state.http_ports })
        }
        "allocate" => {
            let installation = installation_arg(&value)?;
            let mut state = state.lock().map_err(|_| "state lock poisoned")?;
            match allocate(config, &mut state, &installation) {
                Ok(port) => {
                    let http_port = state.http_ports.get(&installation).copied();
                    serde_json::json!({ "ok": true, "port": port, "httpPort": http_port })
                }
                Err(error) => serde_json::json!({ "ok": false, "error": error.to_string() }),
            }
        }
        "set-upstream" => {
            let installation = installation_arg(&value)?;
            let host = value
                .get("host")
                .and_then(|value| value.as_str())
                .ok_or("missing host")?;
            let port = value
                .get("port")
                .and_then(|value| value.as_u64())
                .and_then(|value| u16::try_from(value).ok())
                .ok_or("invalid port")?;
            let proxy_header = proxy_header_from_json(value.get("proxyHeader"))?;
            let mut state = state.lock().map_err(|_| "state lock poisoned")?;
            match set_upstream_with_header(
                config,
                &mut state,
                &installation,
                host,
                port,
                proxy_header,
            ) {
                Ok(()) => serde_json::json!({ "ok": true }),
                Err(error) => serde_json::json!({ "ok": false, "error": error.to_string() }),
            }
        }
        "release" => {
            let installation = installation_arg(&value)?;
            let mut state = state.lock().map_err(|_| "state lock poisoned")?;
            match release(config, &mut state, &installation) {
                Ok(()) => serde_json::json!({ "ok": true }),
                Err(error) => serde_json::json!({ "ok": false, "error": error.to_string() }),
            }
        }
        "app-storage-usage" => app_storage_usage(config, &value),
        "app-data-remove" => app_data_remove(config, &value),
        "refresh-tls" => match refresh_tls(config) {
            Ok(()) => {
                let _ = reload_nginx(config);
                serde_json::json!({ "ok": true })
            }
            Err(error) => serde_json::json!({ "ok": false, "error": error.to_string() }),
        },
        "system-update-status" => system_update_status(config),
        "system-update-confirm" | "system-update-rollback"
            if SYSTEM_UPDATE_RUNNING.load(std::sync::atomic::Ordering::Acquire) =>
        {
            serde_json::json!({ "ok": false, "error": "update-in-progress" })
        }
        "system-update-confirm" => {
            system_update_helper(config, &["confirm"], Duration::from_secs(30))
        }
        "system-update-rollback" => {
            system_update_helper(config, &["rollback"], Duration::from_secs(60))
        }
        "web-settings" => {
            let state = state.lock().map_err(|_| "state lock poisoned")?;
            serde_json::json!({
                "ok": true,
                "redirectHttpToHttps": state.redirect_http_to_https,
            })
        }
        "web-settings-apply" => {
            let Some(enabled) = value
                .get("redirectHttpToHttps")
                .and_then(serde_json::Value::as_bool)
            else {
                return serve_error_response(&mut stream, "invalid-web-setting");
            };
            let mut state = state.lock().map_err(|_| "state lock poisoned")?;
            if state.redirect_http_to_https != enabled {
                state.redirect_http_to_https = enabled;
                if let Err(error) = save_state(config, &state) {
                    return serve_io_error_response(&mut stream, &error);
                }
                if let Err(error) = write_http_redirect(config, &state) {
                    return serve_io_error_response(&mut stream, &error);
                }
                if let Err(error) = write_all_app_confs(config, &state) {
                    return serve_io_error_response(&mut stream, &error);
                }
                let _ = reload_nginx(config);
            }
            serde_json::json!({
                "ok": true,
                "redirectHttpToHttps": enabled,
            })
        }
        "network-settings" => network_settings_value(config),
        "network-wired-apply" => match apply_wired_config(config, &value) {
            Ok(()) => match restart_network_services() {
                Ok(()) => serde_json::json!({ "ok": true }),
                Err(error) => {
                    serde_json::json!({ "ok": false, "error": "network-reload-failed", "detail": error })
                }
            },
            Err(error) => {
                serde_json::json!({ "ok": false, "error": "invalid-network-setting", "detail": error })
            }
        },
        "network-wifi-apply" => match apply_wifi_profile(config, &value) {
            Ok(()) => match restart_wifi_services() {
                Ok(()) => serde_json::json!({ "ok": true }),
                Err(error) => {
                    serde_json::json!({ "ok": false, "error": "network-reload-failed", "detail": error })
                }
            },
            Err(error) => {
                serde_json::json!({ "ok": false, "error": "invalid-wifi-setting", "detail": error })
            }
        },
        "network-wifi-forget" => match forget_wifi_profile(config, &value) {
            Ok(()) => match restart_wifi_services() {
                Ok(()) => serde_json::json!({ "ok": true }),
                Err(error) => {
                    serde_json::json!({ "ok": false, "error": "network-reload-failed", "detail": error })
                }
            },
            Err(error) => {
                serde_json::json!({ "ok": false, "error": "invalid-wifi-setting", "detail": error })
            }
        },
        "ping" => serde_json::json!({ "ok": true }),
        "set-hostname" => {
            let hostname = value
                .get("hostname")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if !valid_device_hostname(hostname) {
                serde_json::json!({ "ok": false, "error": "invalid-hostname" })
            } else {
                match CString::new(hostname) {
                    Ok(name) => {
                        let result = unsafe { libc::sethostname(name.as_ptr(), hostname.len()) };
                        if result == 0 {
                            serde_json::json!({ "ok": true })
                        } else {
                            serde_json::json!({ "ok": false, "error": "hostname-failed" })
                        }
                    }
                    Err(_) => serde_json::json!({ "ok": false, "error": "invalid-hostname" }),
                }
            }
        }
        "system-reboot" => system_power(config, state, "restarting", "reboot", "reboot-failed"),
        "system-poweroff" => system_power(
            config,
            state,
            "shutting-down",
            "poweroff",
            "poweroff-failed",
        ),
        "terminal-open" => match terminal_open(config, &value) {
            Ok(socket) => serde_json::json!({ "ok": true, "socket": socket }),
            Err(error) => serde_json::json!({ "ok": false, "error": error }),
        },
        "root-terminal-open" => match terminal_open_root(config) {
            Ok(socket) => serde_json::json!({ "ok": true, "socket": socket }),
            Err(error) => serde_json::json!({ "ok": false, "error": error }),
        },
        "linux-auth-sync" => {
            match run_command("/usr/bin/python3", &["/usr/libexec/rumahl-linux-auth.py"]) {
                Ok(()) => serde_json::json!({ "ok": true }),
                Err(error) => serde_json::json!({
                    "ok": false,
                    "error": "linux-auth-sync-failed",
                    "detail": error.to_string(),
                }),
            }
        }
        "linux-auth-state" => linux_auth_state(),
        "process-signal" => process_signal(&value),
        _ => serde_json::json!({ "ok": false, "error": "unknown operation" }),
    };
    serde_json::to_writer(&mut stream, &response)?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    Ok(())
}

/// Removes one app's private data directory. The broker runs as root, so it
/// can remove trees created by arbitrary container UIDs with restrictive
/// modes that the unprivileged platform service cannot delete.
fn app_data_remove(config: &Config, value: &serde_json::Value) -> serde_json::Value {
    let app_id = value
        .get("appId")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    if app_id.is_empty()
        || app_id.len() > 255
        || app_id == "."
        || app_id == ".."
        || !app_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return serde_json::json!({ "ok": false, "error": "invalid-app-id" });
    }
    let target = config.apps_root.join(app_id);
    let metadata = match std::fs::symlink_metadata(&target) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return serde_json::json!({ "ok": true });
        }
        Err(_) => return serde_json::json!({ "ok": false, "error": "unreadable" }),
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return serde_json::json!({ "ok": false, "error": "invalid-app-data" });
    }
    match std::fs::remove_dir_all(&target) {
        Ok(()) => serde_json::json!({ "ok": true }),
        Err(_) => serde_json::json!({ "ok": false, "error": "remove-failed" }),
    }
}

/// Measures one app's private data directory. The broker runs as root, so it
/// can read trees created by arbitrary container UIDs with 0600/0700 modes
/// that the unprivileged platform service cannot traverse. Only metadata is
/// read; symlinks are never followed and the walk is bounded.
fn app_storage_usage(config: &Config, value: &serde_json::Value) -> serde_json::Value {
    let app_id = value
        .get("appId")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    if app_id.is_empty()
        || app_id.len() > 255
        || app_id == "."
        || app_id == ".."
        || !app_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return serde_json::json!({ "ok": false, "error": "invalid-app-id" });
    }
    let root = config.apps_root.join(app_id);
    let mut total = 0_u64;
    let mut seen = 0_usize;
    if let Err(code) = walk_app_storage(&root, 0, &mut total, &mut seen) {
        return serde_json::json!({ "ok": false, "error": code });
    }
    serde_json::json!({ "ok": true, "bytes": total })
}

fn walk_app_storage(
    path: &Path,
    depth: usize,
    total: &mut u64,
    seen: &mut usize,
) -> Result<(), &'static str> {
    const MAX_DEPTH: usize = 64;
    const MAX_INODES: usize = 250_000;
    if depth > MAX_DEPTH {
        return Err("too-deep");
    }
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err("unreadable"),
    };
    if metadata.file_type().is_symlink() {
        return Ok(());
    }
    if !metadata.is_dir() {
        return Ok(());
    }
    let entries = std::fs::read_dir(path).map_err(|_| "unreadable")?;
    for entry in entries {
        let entry = entry.map_err(|_| "unreadable")?;
        *seen += 1;
        if *seen > MAX_INODES {
            return Err("too-large");
        }
        let metadata = entry.metadata().map_err(|_| "unreadable")?;
        let file_type = metadata.file_type();
        if file_type.is_dir() {
            walk_app_storage(&entry.path(), depth + 1, total, seen)?;
        } else if file_type.is_file() {
            *total = total.saturating_add(metadata.len());
        }
    }
    Ok(())
}

fn linux_auth_state() -> serde_json::Value {
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let shadow = std::fs::read_to_string("/etc/shadow").unwrap_or_default();
    let shadow_map: BTreeMap<String, String> = shadow
        .lines()
        .filter_map(|line| {
            let (name, rest) = line.split_once(':')?;
            let hash = rest.split(':').next()?;
            Some((name.to_owned(), hash.to_owned()))
        })
        .collect();
    let mut accounts = Vec::new();
    for line in passwd.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() < 7 {
            continue;
        }
        let username = fields[0];
        let Ok(uid) = fields[2].parse::<u32>() else {
            continue;
        };
        let display = fields[4].trim();
        let home = fields[5];
        let shell = fields[6];
        if uid < 1000
            || home != format!("/user/{username}")
            || !matches!(shell, "/bin/sh" | "/bin/bash")
            || !valid_linux_username(username)
        {
            continue;
        }
        let raw = shadow_map.get(username).map(String::as_str).unwrap_or("");
        let mut hash = raw;
        let mut active = true;
        while let Some(rest) = hash.strip_prefix('!') {
            active = false;
            hash = rest;
        }
        if hash.is_empty() || hash.starts_with('*') {
            active = false;
        }
        let password_hash = if hash.starts_with("$6$") {
            serde_json::Value::String(hash.to_owned())
        } else {
            serde_json::Value::Null
        };
        let display = if display.is_empty() {
            username
        } else {
            display
        };
        accounts.push(serde_json::json!({
            "username": username,
            "displayName": display.chars().take(128).collect::<String>(),
            "passwordHash": password_hash,
            "active": active,
        }));
    }
    serde_json::json!({ "ok": true, "accounts": accounts })
}

fn valid_linux_username(value: &str) -> bool {
    (1..=32).contains(&value.len())
        && value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
        })
}

struct LinuxAccount {
    uid: u32,
    gid: u32,
    home: PathBuf,
    shell: String,
}

fn protected_process(pid: u32, command: &str, comm: &str) -> bool {
    if pid <= 1 {
        return true;
    }
    let text = format!("{} {}", command, comm).to_ascii_lowercase();
    [
        "rumahl-platform-service",
        "rumahl-runtime-supervisor",
        "rumahl-host-config",
        "rumahl-recovery",
        "frontend/packages/ssr/server.js",
        "rumahl-network-config",
        "rumahl-linux-auth",
        "rumahl-first-boot",
        "rumahl-hosts",
        "rumahl-grow-data",
    ]
    .iter()
    .any(|marker| text.contains(marker))
}

fn process_uid(pid: u32) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in status.lines() {
        if let Some(value) = line.strip_prefix("Uid:") {
            return value.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

fn process_command(pid: u32) -> String {
    let command = std::fs::read(format!("/proc/{pid}/cmdline"))
        .map(|bytes| {
            String::from_utf8_lossy(&bytes)
                .split('\0')
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .unwrap_or_default()
        .trim()
        .to_owned();
    format!("{command} {comm}")
}

fn process_signal(value: &serde_json::Value) -> serde_json::Value {
    let username = value
        .get("username")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    if !valid_linux_username(username) {
        return serde_json::json!({ "ok": false, "error": "invalid-username" });
    }
    let Some(account) = linux_account(username) else {
        return serde_json::json!({ "ok": false, "error": "unknown-account" });
    };
    if account.uid < 1000 {
        return serde_json::json!({ "ok": false, "error": "unknown-account" });
    }
    let admin = value
        .get("admin")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let signal = match value.get("signal").and_then(serde_json::Value::as_str) {
        Some("terminate") => libc::SIGTERM,
        Some("kill") => libc::SIGKILL,
        Some("suspend") => libc::SIGSTOP,
        Some("resume") => libc::SIGCONT,
        _ => return serde_json::json!({ "ok": false, "error": "invalid-signal" }),
    };
    let Some(pids) = value.get("pids").and_then(serde_json::Value::as_array) else {
        return serde_json::json!({ "ok": false, "error": "invalid-pids" });
    };
    if pids.is_empty() || pids.len() > 64 {
        return serde_json::json!({ "ok": false, "error": "invalid-pids" });
    }
    let mut results = Vec::new();
    for entry in pids {
        let Some(pid) = entry.as_u64().and_then(|pid| u32::try_from(pid).ok()) else {
            results.push(serde_json::json!({ "pid": entry, "ok": false, "error": "invalid-pid" }));
            continue;
        };
        if pid == 0 || pid > i32::MAX as u32 {
            results.push(serde_json::json!({ "pid": pid, "ok": false, "error": "invalid-pid" }));
            continue;
        }
        if protected_process(pid, &process_command(pid), "") {
            results.push(
                serde_json::json!({ "pid": pid, "ok": false, "error": "core-process-protected" }),
            );
            continue;
        }
        if !admin {
            let Some(owner) = process_uid(pid) else {
                results.push(
                    serde_json::json!({ "pid": pid, "ok": false, "error": "permission-denied" }),
                );
                continue;
            };
            if owner != account.uid {
                results.push(
                    serde_json::json!({ "pid": pid, "ok": false, "error": "permission-denied" }),
                );
                continue;
            }
        }
        // Safety: kill takes a PID and signal number; validation happened above.
        let status = unsafe { libc::kill(pid as i32, signal) };
        if status == 0 {
            results.push(serde_json::json!({ "pid": pid, "ok": true }));
        } else {
            let error = std::io::Error::last_os_error();
            let code = if error.raw_os_error() == Some(libc::EPERM) {
                "permission-denied"
            } else {
                "signal-failed"
            };
            results.push(serde_json::json!({ "pid": pid, "ok": false, "error": code }));
        }
    }
    serde_json::json!({ "ok": true, "results": results })
}

fn linux_account(username: &str) -> Option<LinuxAccount> {
    let name = CString::new(username).ok()?;
    // Safety: getpwnam returns a pointer into static storage; every field is
    // copied before returning and no other thread calls getpwnam concurrently.
    let entry = unsafe { libc::getpwnam(name.as_ptr()) };
    if entry.is_null() {
        return None;
    }
    let uid = unsafe { (*entry).pw_uid };
    let gid = unsafe { (*entry).pw_gid };
    let home = unsafe { CStr::from_ptr((*entry).pw_dir) }
        .to_str()
        .ok()?
        .to_owned();
    let shell = unsafe { CStr::from_ptr((*entry).pw_shell) }
        .to_str()
        .ok()?
        .to_owned();
    Some(LinuxAccount {
        uid,
        gid,
        home: PathBuf::from(home),
        shell,
    })
}

fn random_socket_token() -> String {
    let mut bytes = [0_u8; 16];
    // Safety: getrandom writes at most bytes.len() into the provided buffer.
    let filled =
        unsafe { libc::getrandom(bytes.as_mut_ptr() as *mut libc::c_void, bytes.len(), 0) };
    if filled == bytes.len() as isize {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    } else {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        format!("{:08x}{:08x}", std::process::id(), nonce as u32)
    }
}

fn recovery_boot_requested(cmdline: &str) -> bool {
    cmdline
        .split_whitespace()
        .any(|token| token == "rumahl.recovery=1")
}

fn recovery_boot() -> bool {
    std::fs::read_to_string("/proc/cmdline").is_ok_and(|cmdline| recovery_boot_requested(&cmdline))
}

fn launch_terminal_socket(config: &Config, username: &str) -> Result<String, &'static str> {
    let parent = config.socket.parent().ok_or("terminal-unavailable")?;
    let directory = parent.join("terminal");
    std::fs::create_dir_all(&directory).map_err(|_| "terminal-unavailable")?;
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o750))
        .map_err(|_| "terminal-unavailable")?;
    if let Some(gid) = config.socket_gid {
        chown(&directory, 0, gid).map_err(|_| "terminal-unavailable")?;
    }
    let socket_path = directory.join(format!("{}.sock", random_socket_token()));
    let mut child = Command::new("/usr/bin/python3")
        .arg("/usr/libexec/rumahl-terminal-host.py")
        .arg(&socket_path)
        .arg(username)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "terminal-unavailable")?;
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut ready = false;
    loop {
        if let Ok(metadata) = std::fs::symlink_metadata(&socket_path)
            && metadata.file_type().is_socket()
        {
            ready = true;
            break;
        }
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    if !ready {
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_file(&socket_path);
        return Err("terminal-unavailable");
    }
    if std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o660)).is_err() {
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_file(&socket_path);
        return Err("terminal-unavailable");
    }
    if let Some(gid) = config.socket_gid
        && chown(&socket_path, 0, gid).is_err()
    {
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_file(&socket_path);
        return Err("terminal-unavailable");
    }
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(socket_path.to_string_lossy().into_owned())
}

fn terminal_open(config: &Config, value: &serde_json::Value) -> Result<String, &'static str> {
    let username = value
        .get("username")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    if !valid_linux_username(username) {
        return Err("invalid-username");
    }
    let Some(account) = linux_account(username) else {
        return Err("unknown-account");
    };
    if account.uid < 1000
        || account.gid < 1000
        || account.home.as_path() != std::path::Path::new(&format!("/user/{username}"))
        || !matches!(account.shell.as_str(), "/bin/sh" | "/bin/bash")
    {
        return Err("unknown-account");
    }
    let Ok(metadata) = std::fs::symlink_metadata(&account.home) else {
        return Err("unknown-account");
    };
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err("unknown-account");
    }
    launch_terminal_socket(config, username)
}

/// The root shell is available only when the machine was booted through the
/// dedicated Recovery Environment GRUB entry. A normal running OS can never
/// request it, even with a valid recovery password.
fn terminal_open_root(config: &Config) -> Result<String, &'static str> {
    if !recovery_boot() {
        return Err("recovery-boot-required");
    }
    if linux_account("root").is_none() {
        return Err("unknown-account");
    }
    launch_terminal_socket(config, "root")
}

fn installation_arg(value: &serde_json::Value) -> Result<String, Box<dyn std::error::Error>> {
    let installation = value
        .get("installation")
        .and_then(|value| value.as_str())
        .ok_or("missing installation")?;
    if !valid_installation(installation) {
        return Err("invalid installation".into());
    }
    Ok(installation.to_owned())
}

fn valid_installation(value: &str) -> bool {
    (32..=36).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte) || byte == b'-')
}

/// Service ports persisted by the platform service are reserved for their
/// apps. Reading them here keeps the broker's dynamic app-origin ports from
/// stealing a manual or OS-assigned service port regardless of allocation
/// order.
fn platform_service_ports(config: &Config) -> Vec<u16> {
    let path = config.platform_state_dir.join("app-service-ports.json");
    let Ok(metadata) = std::fs::symlink_metadata(&path) else {
        return Vec::new();
    };
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 512 * 1024 {
        return Vec::new();
    }
    let Ok(bytes) = std::fs::read(&path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return Vec::new();
    };
    let mut ports = Vec::new();
    if let Some(apps) = value.get("apps").and_then(|value| value.as_object()) {
        for entries in apps.values() {
            let Some(entries) = entries.as_object() else {
                continue;
            };
            for entry in entries.values() {
                for field in ["auto", "manual"] {
                    if let Some(port) = entry
                        .get(field)
                        .and_then(|value| value.as_u64())
                        .and_then(|port| u16::try_from(port).ok())
                    {
                        ports.push(port);
                    }
                }
            }
        }
    }
    ports
}

fn allocate_http_port(config: &Config, state: &State) -> io::Result<u16> {
    let reserved = platform_service_ports(config);
    for _ in 0..64 {
        let listener = std::net::TcpListener::bind(("0.0.0.0", 0))?;
        let port = listener.local_addr()?.port();
        drop(listener);
        if port > 1023
            && !reserved.contains(&port)
            && !state.ports.values().any(|candidate| *candidate == port)
            && !state
                .http_ports
                .values()
                .any(|candidate| *candidate == port)
        {
            return Ok(port);
        }
    }
    Err(io::Error::other("could not allocate a free HTTP app port"))
}

fn allocate_port_pair(config: &Config, state: &State) -> io::Result<(u16, u16)> {
    let reserved = platform_service_ports(config);
    for _ in 0..64 {
        // Hold both listeners until both ports are known so the pair cannot
        // collide with itself or a concurrently freed port.
        let tls = std::net::TcpListener::bind(("0.0.0.0", 0))?;
        let http = std::net::TcpListener::bind(("0.0.0.0", 0))?;
        let tls_port = tls.local_addr()?.port();
        let http_port = http.local_addr()?.port();
        drop(tls);
        drop(http);
        if tls_port > 1023
            && http_port > 1023
            && tls_port != http_port
            && !reserved.contains(&tls_port)
            && !reserved.contains(&http_port)
            && !state
                .ports
                .values()
                .any(|candidate| *candidate == tls_port || *candidate == http_port)
            && !state
                .http_ports
                .values()
                .any(|candidate| *candidate == tls_port || *candidate == http_port)
        {
            return Ok((tls_port, http_port));
        }
    }
    Err(io::Error::other(
        "could not allocate free HTTPS/HTTP app ports",
    ))
}

fn allocate(config: &Config, state: &mut State, installation: &str) -> io::Result<u16> {
    if let Some(port) = state.ports.get(installation).copied() {
        if !state.http_ports.contains_key(installation) {
            let http_port = allocate_http_port(config, state)?;
            state.http_ports.insert(installation.to_owned(), http_port);
            write_app_conf(config, state, installation)?;
            save_state(config, state)?;
            write_ports_file(config, state)?;
            let _ = reload_nginx(config);
        }
        return Ok(port);
    }
    let (port, http_port) = allocate_port_pair(config, state)?;
    state.ports.insert(installation.to_owned(), port);
    state.http_ports.insert(installation.to_owned(), http_port);
    write_app_conf(config, state, installation)?;
    save_state(config, state)?;
    write_ports_file(config, state)?;
    let _ = reload_nginx(config);
    Ok(port)
}

fn docker_private(host: Ipv4Addr) -> bool {
    let octets = host.octets();
    host.is_private() || (octets[0] == 100 && (64..=127).contains(&octets[1]))
}

#[cfg(test)]
fn set_upstream(
    config: &Config,
    state: &mut State,
    installation: &str,
    host: &str,
    port: u16,
) -> io::Result<()> {
    set_upstream_with_header(config, state, installation, host, port, None)
}

fn set_upstream_with_header(
    config: &Config,
    state: &mut State,
    installation: &str,
    host: &str,
    port: u16,
    proxy_header: Option<ProxyHeader>,
) -> io::Result<()> {
    let address = host
        .parse::<Ipv4Addr>()
        .map_err(|_| io::Error::other("invalid upstream host"))?;
    // Container-internal endpoints may legally listen on privileged ports
    // (Nginx Proxy Manager uses 81, Pi-hole uses 80). Only port 0 is invalid.
    if port == 0 || address.is_loopback() || !docker_private(address) {
        return Err(io::Error::other(
            "upstream must be a private container address",
        ));
    }
    if !state.ports.contains_key(installation) {
        allocate(config, state, installation)?;
    }
    let replacement = Upstream {
        host: host.to_owned(),
        port,
        proxy_header,
    };
    if state.upstreams.get(installation) == Some(&replacement) {
        return Ok(());
    }
    state.upstreams.insert(installation.to_owned(), replacement);
    write_app_conf(config, state, installation)?;
    save_state(config, state)?;
    write_ports_file(config, state)?;
    let _ = reload_nginx(config);
    Ok(())
}

fn release(config: &Config, state: &mut State, installation: &str) -> io::Result<()> {
    state.upstreams.remove(installation);
    state.http_ports.remove(installation);
    if let Some(port) = state.ports.remove(installation) {
        let _ = std::fs::remove_file(config.app_conf_dir.join(format!("{port}.conf")));
        save_state(config, state)?;
        write_ports_file(config, state)?;
        let _ = reload_nginx(config);
    }
    Ok(())
}

fn write_all_app_confs(config: &Config, state: &State) -> io::Result<()> {
    if let Ok(entries) = std::fs::read_dir(&config.app_conf_dir) {
        for entry in entries.flatten() {
            if entry
                .path()
                .extension()
                .is_some_and(|value| value == "conf")
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    for installation in state.ports.keys() {
        write_app_conf(config, state, installation)?;
    }
    Ok(())
}

fn valid_host(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        && !value.starts_with('.')
        && !value.ends_with('.')
}

fn frame_ancestors(config: &Config) -> String {
    let mut origins = vec!["'self'".to_owned()];
    for host in read_lines(&config.hosts_file) {
        if valid_host(&host) {
            origins.push(format!("https://{host}"));
            origins.push(format!("http://{host}"));
        }
    }
    for ip in read_lines(&config.ips_file) {
        if let Ok(address) = ip.parse::<std::net::IpAddr>() {
            let host = match address {
                std::net::IpAddr::V6(_) => format!("[{ip}]"),
                std::net::IpAddr::V4(_) => ip,
            };
            origins.push(format!("https://{host}"));
            origins.push(format!("http://{host}"));
        }
    }
    origins.join(" ")
}

fn container_location(upstream: &Upstream, ancestors: &str) -> String {
    let proxy_header = upstream
        .proxy_header
        .as_ref()
        .map(|header| {
            format!(
                "        proxy_set_header {} {};\n",
                header.name, header.value
            )
        })
        .unwrap_or_default();
    format!(
        r#"    # Container apps receive large media uploads directly; their own app
    # layer enforces upload limits and nginx streams the body unbuffered.
    client_max_body_size 0;
    # The launch token is exchanged for an app-scoped cookie by the platform.
    # Every subsequent request, including absolute paths and POSTs, is
    # authorized against that cookie before it reaches the container.
    location = /_rumahl/os-file-bridge.js {{
        alias /usr/share/rumahl/app-file-bridge.js;
        default_type application/javascript;
        add_header Cache-Control "no-cache" always;
        add_header X-Content-Type-Options nosniff always;
    }}
    location = /_rumahl/authorize {{
        internal;
        proxy_pass http://rumahl_platform;
        proxy_pass_request_body off;
        proxy_set_header Content-Length "";
        proxy_set_header Host $http_host;
        proxy_set_header Cookie $http_cookie;
        proxy_set_header X-Original-URI $request_uri;
        proxy_set_header X-Forwarded-Proto $scheme;
    }}
    location ^~ /launch/ {{
        proxy_pass http://rumahl_platform;
        proxy_http_version 1.1;
        proxy_set_header Host $http_host;
        proxy_set_header Cookie "";
        proxy_set_header Authorization "";
        proxy_set_header Connection close;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header X-User-Id "";
        proxy_set_header X-Session-Id "";
        proxy_set_header X-Forwarded-User "";
        proxy_buffering off;
        proxy_read_timeout 15s;
    }}
    location / {{
        auth_request /_rumahl/authorize;
        error_page 403 = @rumahl_app_forbidden;
        error_page 500 502 503 504 = @rumahl_app_unavailable;
        proxy_hide_header Permissions-Policy;
        # Container apps run in the shell's iframe on their own app origin.
        proxy_hide_header X-Frame-Options;
        # Apps such as Immich or Home Assistant send frame-ancestors 'self',
        # which only allows their own port. Replace the upstream CSP framing
        # directive with one that permits the current shell origins while
        # keeping the app embedded in its sandboxed iframe.
        proxy_hide_header Content-Security-Policy;
        proxy_hide_header Content-Security-Policy-Report-Only;
        # Apps such as Home Assistant/Immich may send CORP same-origin; the
        # shell runs on another port (origin), so that would block the frame
        # with ERR_BLOCKED_BY_RESPONSE.NotSameOrigin.
        proxy_hide_header Cross-Origin-Resource-Policy;
        add_header Content-Security-Policy "frame-ancestors {ancestors}" always;
        add_header Permissions-Policy "camera=(), microphone=(), geolocation=(), payment=(), usb=(), clipboard-read=(), clipboard-write=()" always;
        proxy_cookie_domain ~.* $host;
        proxy_pass http://{host}:{port};
        proxy_http_version 1.1;
        proxy_set_header Host $http_host;
        proxy_set_header Accept-Encoding "";
        # Inject the file-picker bridge into HTML documents. The script runs in
        # the app origin and delegates file dialogs to the rumahl OS Files UI.
        sub_filter_types text/html;
        sub_filter_once on;
        sub_filter '</head>' '<script src="/_rumahl/os-file-bridge.js"></script></head>';
        # Do not announce an untrusted reverse proxy via X-Forwarded-For:
        # Home Assistant (and other apps with strict forwarded-header checks)
        # rejects requests from a proxy that is not configured in the app.
        proxy_set_header X-Forwarded-For "";
        proxy_set_header X-Forwarded-Host $http_host;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $rumahl_connection;
        proxy_set_header X-User-Id "";
        proxy_set_header X-Session-Id "";
        proxy_set_header X-Forwarded-User "";
        proxy_set_header Forwarded "";
{proxy_header}        proxy_buffering off;
        proxy_request_buffering off;
        proxy_read_timeout 300s;
        proxy_send_timeout 300s;
    }}
    # Local proxy/auth failures render a small bridge page that reports the
    # error to the shell, which replaces the iframe with its custom error view
    # instead of showing a browser/nginx error page inside the app window.
    location @rumahl_app_forbidden {{
        default_type text/html;
        add_header Cache-Control "no-store" always;
        add_header Content-Security-Policy "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; frame-ancestors {ancestors}" always;
        return 403 '<!doctype html><html><head><meta charset="utf-8"><title>rumahl OS</title><style>html,body{{margin:0;height:100%;display:grid;place-items:center;background:transparent;color:#888;font:13px system-ui,sans-serif}}</style></head><body><script>try{{parent.postMessage({{type:"rumahl:app-error",code:"forbidden",status:403}},"*")}}catch(e){{}}</script></body></html>';
    }}
    location @rumahl_app_unavailable {{
        default_type text/html;
        add_header Cache-Control "no-store" always;
        add_header Content-Security-Policy "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; frame-ancestors {ancestors}" always;
        return 503 '<!doctype html><html><head><meta charset="utf-8"><title>rumahl OS</title><style>html,body{{margin:0;height:100%;display:grid;place-items:center;background:transparent;color:#888;font:13px system-ui,sans-serif}}</style></head><body><script>try{{parent.postMessage({{type:"rumahl:app-error",code:"unavailable",status:503}},"*")}}catch(e){{}}</script></body></html>';
    }}
"#,
        host = upstream.host,
        port = upstream.port,
        proxy_header = proxy_header,
        ancestors = ancestors,
    )
}

fn http_redirect_block(state: &State, https_port: u16) -> String {
    if !state.redirect_http_to_https {
        return String::new();
    }
    let port_suffix = if https_port == 443 {
        String::new()
    } else {
        format!(":{https_port}")
    };
    format!("    if ($scheme = http) {{ return 301 https://$host{port_suffix}$request_uri; }}\n")
}

fn write_http_redirect(config: &Config, state: &State) -> io::Result<()> {
    let body = if state.redirect_http_to_https {
        "if ($scheme = http) { return 301 https://$host$request_uri; }\n"
    } else {
        "# HTTP stays available on port 80.\n"
    };
    atomic_write(
        &config
            .app_conf_dir
            .with_file_name("rumahl-http-redirect.inc"),
        body.as_bytes(),
        0o644,
    )
}

fn write_host_lifecycle(config: &Config, state: &str) -> io::Result<()> {
    let body = format!("{{\"state\":\"{state}\"}}\n");
    atomic_write(
        &config.app_conf_dir.with_file_name("rumahl-lifecycle.json"),
        body.as_bytes(),
        0o644,
    )
}

fn write_app_conf(config: &Config, state: &State, installation: &str) -> io::Result<()> {
    let Some(port) = state.ports.get(installation).copied() else {
        return Ok(());
    };
    let http_port = state.http_ports.get(installation).copied();
    std::fs::create_dir_all(&config.app_conf_dir)?;
    let tls = config.tls_dir.display();
    let http_listen = http_port
        .map(|port| format!("    listen {port};\n"))
        .unwrap_or_default();
    let mut body = String::new();
    let ancestors = frame_ancestors(config);
    let host_redirect = http_redirect_block(state, 443);
    let port_redirect = http_redirect_block(state, port);
    if let Some(upstream) = state.upstreams.get(installation) {
        let names: Vec<String> = read_lines(&config.hosts_file)
            .into_iter()
            .filter(|host| valid_host(host))
            .map(|host| format!("{installation}.apps.{host}"))
            .collect();
        if !names.is_empty() {
            body.push_str(&format!(
                r#"server {{
    listen 80;
    listen 443 ssl;
    server_name {names};
    ssl_certificate {tls}/fullchain.pem;
    ssl_certificate_key {tls}/key.pem;
    ssl_protocols TLSv1.2 TLSv1.3;
{host_redirect}    access_log off;
    add_header X-Content-Type-Options nosniff always;
    add_header Origin-Agent-Cluster "?1" always;
{location}}}
"#,
                names = names.join(" "),
                tls = tls,
                host_redirect = host_redirect,
                location = container_location(upstream, &ancestors),
            ));
        }
        body.push_str(&format!(
            r#"server {{
{http_listen}    listen {port} ssl;
    server_name _;
    ssl_certificate {tls}/fullchain.pem;
    ssl_certificate_key {tls}/key.pem;
    ssl_protocols TLSv1.2 TLSv1.3;
{port_redirect}    access_log off;
    add_header X-Content-Type-Options nosniff always;
    add_header Origin-Agent-Cluster "?1" always;
{location}}}
"#,
            http_listen = http_listen,
            port = port,
            tls = tls,
            port_redirect = port_redirect,
            location = container_location(upstream, &ancestors),
        ));
    } else {
        body.push_str(&format!(
            r#"server {{
{http_listen}    listen {port} ssl;
    server_name _;
    ssl_certificate {tls}/fullchain.pem;
    ssl_certificate_key {tls}/key.pem;
    ssl_protocols TLSv1.2 TLSv1.3;
{port_redirect}    client_max_body_size 1k;
    access_log off;
    add_header X-Content-Type-Options nosniff always;
    location / {{
        proxy_pass http://rumahl_platform;
        proxy_http_version 1.1;
        proxy_set_header Host $http_host;
        proxy_set_header Origin $http_origin;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header Cookie "";
        proxy_set_header Authorization "";
        proxy_set_header Connection close;
        proxy_set_header X-User-Id "";
        proxy_set_header X-Session-Id "";
        proxy_set_header X-Forwarded-User "";
        proxy_buffering off;
        proxy_read_timeout 15s;
    }}
}}
"#,
            http_listen = http_listen,
            port = port,
            tls = tls,
            port_redirect = port_redirect,
        ));
    }
    atomic_write(
        &config.app_conf_dir.join(format!("{port}.conf")),
        body.as_bytes(),
        0o600,
    )
}

fn load_state(config: &Config) -> io::Result<State> {
    let path = config.state_dir.join("app-ports.json");
    let Ok(bytes) = std::fs::read(path) else {
        return Ok(State::default());
    };
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let mut state = State {
        redirect_http_to_https: value
            .get("redirectHttpToHttps")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        ..State::default()
    };
    if let Some(ports) = value.get("ports").and_then(|value| value.as_object()) {
        for (installation, port) in ports {
            if !valid_installation(installation) {
                continue;
            }
            if let Some(port) = port.as_u64().and_then(|port| u16::try_from(port).ok())
                && port > 1023
            {
                state.ports.insert(installation.clone(), port);
            }
        }
    }
    if let Some(ports) = value.get("httpPorts").and_then(|value| value.as_object()) {
        for (installation, port) in ports {
            if !state.ports.contains_key(installation) || !valid_installation(installation) {
                continue;
            }
            if let Some(port) = port.as_u64().and_then(|port| u16::try_from(port).ok())
                && port > 1023
                && state.ports.get(installation) != Some(&port)
                && !state
                    .http_ports
                    .values()
                    .any(|candidate| *candidate == port)
            {
                state.http_ports.insert(installation.clone(), port);
            }
        }
    }
    if let Some(upstreams) = value.get("upstreams").and_then(|value| value.as_object()) {
        for (installation, upstream) in upstreams {
            if !valid_installation(installation) || !state.ports.contains_key(installation) {
                continue;
            }
            let Some(host) = upstream.get("host").and_then(|value| value.as_str()) else {
                continue;
            };
            let Ok(address) = host.parse::<Ipv4Addr>() else {
                continue;
            };
            let Some(port) = upstream
                .get("port")
                .and_then(|value| value.as_u64())
                .and_then(|value| u16::try_from(value).ok())
                .filter(|port| *port > 0)
            else {
                continue;
            };
            if address.is_loopback() || !docker_private(address) {
                continue;
            }
            let proxy_header =
                proxy_header_from_json(upstream.get("proxyHeader")).map_err(io::Error::other)?;
            state.upstreams.insert(
                installation.clone(),
                Upstream {
                    host: host.to_owned(),
                    port,
                    proxy_header,
                },
            );
        }
    }
    Ok(state)
}

fn save_state(config: &Config, state: &State) -> io::Result<()> {
    let upstreams: BTreeMap<&String, serde_json::Value> = state
        .upstreams
        .iter()
        .map(|(installation, upstream)| {
            let mut value = serde_json::json!({
                "host": upstream.host,
                "port": upstream.port,
            });
            if let Some(header) = &upstream.proxy_header {
                value["proxyHeader"] = serde_json::json!({
                    "name": header.name,
                    "value": header.value,
                });
            }
            (installation, value)
        })
        .collect();
    let body = serde_json::to_vec(&serde_json::json!({
        "ports": &state.ports,
        "httpPorts": &state.http_ports,
        "upstreams": upstreams,
        "redirectHttpToHttps": state.redirect_http_to_https,
    }))?;
    atomic_write(&config.state_dir.join("app-ports.json"), &body, 0o600)
}

/// Read-only copy for the unprivileged platform service.
fn write_ports_file(config: &Config, state: &State) -> io::Result<()> {
    let upstreams: BTreeMap<&String, String> = state
        .upstreams
        .iter()
        .map(|(installation, upstream)| {
            (installation, format!("{}:{}", upstream.host, upstream.port))
        })
        .collect();
    let body = serde_json::to_vec(&serde_json::json!({
        "ports": &state.ports,
        "httpPorts": &state.http_ports,
        "upstreams": upstreams,
    }))?;
    atomic_write(&config.ports_file, &body, 0o644)
}

fn atomic_write(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    let Some(parent) = path.parent() else {
        return Err(io::Error::other("path has no parent"));
    };
    std::fs::create_dir_all(parent)?;
    let temporary = path.with_extension("new");
    {
        let mut file = std::fs::File::create(&temporary)?;
        std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(mode))?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(&temporary, path)?;
    if let Ok(directory) = std::fs::File::open(parent) {
        let _ = directory.sync_all();
    }
    Ok(())
}

fn refresh_tls(config: &Config) -> Result<(), Box<dyn std::error::Error>> {
    let ca_cert = config.ca_dir.join("ca.pem");
    let ca_key = config.ca_dir.join("ca-key.pem");
    if !ca_cert.is_file() || !ca_key.is_file() {
        return Err("device CA is not provisioned".into());
    }
    let hosts = read_lines(&config.hosts_file);
    let ips = read_lines(&config.ips_file);
    if hosts.is_empty() {
        return Err("no shell hosts are configured".into());
    }
    let mut sans = Vec::new();
    for host in &hosts {
        sans.push(format!("DNS:{host}"));
        sans.push(format!("DNS:*.apps.{host}"));
    }
    for ip in &ips {
        if ip.parse::<std::net::IpAddr>().is_ok() {
            sans.push(format!("IP:{ip}"));
        }
    }
    let fingerprint = sans.join(",");
    let sans_file = config.tls_dir.join(".sans");
    let cert = config.tls_dir.join("fullchain.pem");
    let key = config.tls_dir.join("key.pem");
    if cert.is_file()
        && key.is_file()
        && std::fs::read_to_string(&sans_file).ok().as_deref() == Some(fingerprint.as_str())
    {
        return Ok(());
    }

    let work = config.state_dir.join("tls-work");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    std::fs::set_permissions(&work, std::fs::Permissions::from_mode(0o700))?;

    let server_conf = format!(
        "[req]\ndistinguished_name = dn\nreq_extensions = req_ext\nprompt = no\n[dn]\nCN = {primary}\n[req_ext]\nsubjectAltName = {sans}\n",
        primary = hosts[0],
        sans = sans.join(",")
    );
    std::fs::write(work.join("server.cnf"), server_conf)?;
    let ext_conf = format!(
        "subjectAltName = {sans}\nbasicConstraints = CA:FALSE\nkeyUsage = digitalSignature, keyEncipherment\nextendedKeyUsage = serverAuth\n",
        sans = sans.join(", ")
    );
    std::fs::write(work.join("ext.cnf"), ext_conf)?;

    let openssl = "/usr/bin/openssl";
    run_command(
        openssl,
        &[
            "req",
            "-new",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-keyout",
            work.join("key.pem").to_str().ok_or("non-UTF-8 path")?,
            "-out",
            work.join("server.csr").to_str().ok_or("non-UTF-8 path")?,
            "-config",
            work.join("server.cnf").to_str().ok_or("non-UTF-8 path")?,
        ],
    )?;
    run_command(
        openssl,
        &[
            "x509",
            "-req",
            "-in",
            work.join("server.csr").to_str().ok_or("non-UTF-8 path")?,
            "-CA",
            ca_cert.to_str().ok_or("non-UTF-8 path")?,
            "-CAkey",
            ca_key.to_str().ok_or("non-UTF-8 path")?,
            "-CAserial",
            work.join("ca.srl").to_str().ok_or("non-UTF-8 path")?,
            "-CAcreateserial",
            "-out",
            work.join("server.crt").to_str().ok_or("non-UTF-8 path")?,
            "-days",
            "825",
            "-sha256",
            "-extfile",
            work.join("ext.cnf").to_str().ok_or("non-UTF-8 path")?,
        ],
    )?;

    let chain = std::fs::read(work.join("server.crt"))?;
    let ca = std::fs::read(&ca_cert)?;
    let mut fullchain = chain;
    fullchain.extend_from_slice(&ca);
    atomic_write(&cert, &fullchain, 0o600)?;
    let server_key = std::fs::read(work.join("key.pem"))?;
    atomic_write(&key, &server_key, 0o600)?;
    atomic_write(&sans_file, fingerprint.as_bytes(), 0o600)?;
    let _ = std::fs::remove_dir_all(&work);
    Ok(())
}

fn run_command(program: &str, arguments: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
    let status = Command::new(program)
        .args(arguments)
        .env_clear()
        .env(
            "PATH",
            "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !status.success() {
        return Err(format!("{program} exited with {status}").into());
    }
    Ok(())
}

/// Watches the device address and host files maintained by
/// `rumahl-hosts.sh`. When DHCP or a network change updates them, the TLS
/// certificate and nginx allowlist are refreshed without waiting for a reboot
/// or blocking first boot on `network-online.target`.
fn spawn_host_refresh_watcher(config: Config, state: Arc<Mutex<State>>) {
    std::thread::spawn(move || {
        let mut hosts = std::fs::read(&config.hosts_file).unwrap_or_default();
        let mut ips = std::fs::read(&config.ips_file).unwrap_or_default();
        loop {
            std::thread::sleep(Duration::from_millis(1000));
            let next_hosts = std::fs::read(&config.hosts_file).unwrap_or_default();
            let next_ips = std::fs::read(&config.ips_file).unwrap_or_default();
            if next_hosts == hosts && next_ips == ips {
                continue;
            }
            hosts = next_hosts;
            ips = next_ips;
            if hosts.is_empty() && ips.is_empty() {
                continue;
            }
            if let Err(error) = refresh_tls(&config) {
                eprintln!("host config: TLS refresh skipped: {error}");
            }
            if let Ok(state) = state.lock() {
                let _ = write_all_app_confs(&config, &state);
            }
            let _ = reload_nginx(&config);
        }
    });
}

fn reload_nginx(_config: &Config) -> io::Result<()> {
    // Signal the nginx master directly. Reloading via systemctl from inside
    // the restricted broker service can fail silently, leaving nginx serving
    // an old certificate or host allowlist even though the files on disk were
    // updated.
    if let Ok(pid_text) = std::fs::read_to_string("/run/nginx.pid")
        && let Ok(pid) = pid_text.trim().parse::<i32>()
        && pid > 1
        && std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .ok()
            .is_some_and(|comm| comm.trim() == "nginx")
        && unsafe { libc::kill(pid, libc::SIGHUP) } == 0
    {
        return Ok(());
    }
    let status = Command::new("/usr/bin/systemctl")
        .args(["reload", "nginx"])
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "nginx reload exited with {status}"
        )))
    }
}

fn read_lines(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .map(|value| {
            value
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    let mut credentials = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // Safety: getsockopt writes exactly one ucred into the provided buffer.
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
        return Err(io::Error::last_os_error());
    }
    Ok(credentials.uid)
}

fn uid_for_user(name: &str) -> Option<u32> {
    let name = CString::new(name).ok()?;
    // Safety: getpwnam returns a pointer into static storage; the value is
    // copied immediately and no other thread calls it concurrently.
    let entry = unsafe { libc::getpwnam(name.as_ptr()) };
    if entry.is_null() {
        None
    } else {
        Some(unsafe { (*entry).pw_uid })
    }
}

fn gid_for_group(name: &str) -> Option<u32> {
    let name = CString::new(name).ok()?;
    let entry = unsafe { libc::getgrnam(name.as_ptr()) };
    if entry.is_null() {
        None
    } else {
        Some(unsafe { (*entry).gr_gid })
    }
}

fn configure_socket(config: &Config) -> io::Result<()> {
    for directory in [config.socket.parent(), config.ports_file.parent()]
        .into_iter()
        .flatten()
    {
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o750))?;
        if let Some(gid) = config.socket_gid {
            chown(directory, 0, gid)?;
        }
    }
    std::fs::set_permissions(&config.socket, std::fs::Permissions::from_mode(0o660))?;
    if let Some(gid) = config.socket_gid {
        chown(&config.socket, 0, gid)?;
    }
    Ok(())
}

fn chown(path: &Path, uid: u32, gid: u32) -> io::Result<()> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    if unsafe { libc::chown(path.as_ptr(), uid, gid) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

struct UpdateBrokerError(&'static str, String);

fn run_helper_capture(
    program: &Path,
    arguments: &[&str],
    timeout: Duration,
) -> io::Result<Vec<u8>> {
    let mut child = Command::new(program)
        .args(arguments)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait()? {
            Some(status) => {
                let mut output = Vec::new();
                if let Some(mut stdout) = child.stdout.take() {
                    let _ = stdout.read_to_end(&mut output);
                }
                let mut stderr = Vec::new();
                if let Some(mut stream) = child.stderr.take() {
                    let _ = stream.read_to_end(&mut stderr);
                }
                if status.success() {
                    return Ok(output);
                }
                let detail = String::from_utf8_lossy(&stderr);
                let detail = detail.trim();
                return Err(io::Error::other(if detail.is_empty() {
                    format!("helper {} exited with {status}", arguments.join(" "))
                } else {
                    format!(
                        "helper {} exited with {status}: {detail}",
                        arguments.join(" ")
                    )
                }));
            }
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::Error::other("helper timed out"));
            }
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn system_update_helper(
    config: &Config,
    arguments: &[&str],
    timeout: Duration,
) -> serde_json::Value {
    if !config.system_update.is_file() {
        return serde_json::json!({ "ok": false, "error": "unsupported" });
    }
    match run_helper_capture(&config.system_update, arguments, timeout) {
        Ok(output) => match serde_json::from_slice::<serde_json::Value>(&output) {
            Ok(value)
                if value
                    .get("ok")
                    .and_then(serde_json::Value::as_bool)
                    .is_some() =>
            {
                value
            }
            Ok(_) => serde_json::json!({ "ok": false, "error": "invalid-helper-response" }),
            Err(error) => serde_json::json!({
                "ok": false,
                "error": "invalid-helper-response",
                "detail": error.to_string(),
            }),
        },
        Err(error) => serde_json::json!({
            "ok": false,
            "error": "helper-failed",
            "detail": error.to_string(),
        }),
    }
}

fn system_update_status(config: &Config) -> serde_json::Value {
    system_update_helper(config, &["status"], Duration::from_secs(10))
}

fn system_update_apply(
    config: &Config,
    value: &serde_json::Value,
) -> Result<serde_json::Value, UpdateBrokerError> {
    if !config.system_update.is_file() {
        return Err(UpdateBrokerError(
            "unsupported",
            "system-update helper is not installed".into(),
        ));
    }
    let artifact = value
        .get("artifact")
        .and_then(|value| value.as_str())
        .ok_or_else(|| UpdateBrokerError("invalid-artifact", "missing artifact".into()))?;
    let path = Path::new(artifact);
    if !path.is_absolute() || !artifact.ends_with(".tar.zst") {
        return Err(UpdateBrokerError(
            "invalid-artifact",
            "unexpected artifact".into(),
        ));
    }
    let canonical = std::fs::canonicalize(path)
        .map_err(|error| UpdateBrokerError("invalid-artifact", error.to_string()))?;
    let base = std::fs::canonicalize(&config.update_dir)
        .map_err(|error| UpdateBrokerError("invalid-artifact", error.to_string()))?;
    if !canonical.starts_with(&base) || canonical == base {
        return Err(UpdateBrokerError(
            "invalid-artifact",
            "artifact is outside the download directory".into(),
        ));
    }
    let metadata = std::fs::metadata(&canonical)
        .map_err(|error| UpdateBrokerError("invalid-artifact", error.to_string()))?;
    if !metadata.is_file() || metadata.len() > 4 * 1024 * 1024 * 1024 {
        return Err(UpdateBrokerError(
            "invalid-artifact",
            "artifact rejected".into(),
        ));
    }
    let result = run_helper_capture(
        &config.system_update,
        &["apply", &canonical.to_string_lossy()],
        Duration::from_secs(900),
    )
    .map_err(|error| UpdateBrokerError("apply-failed", error.to_string()))?;
    let text = String::from_utf8_lossy(&result);
    Ok(text
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .unwrap_or_else(|| serde_json::json!({ "ok": true })))
}

fn valid_device_hostname(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 63
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !value.starts_with('-')
        && !value.ends_with('-')
}

fn valid_interface(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 15
        && value != "lo"
        && value != "."
        && value != ".."
        && !value.starts_with('.')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

fn valid_ssid(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 32
        && value != "."
        && value != ".."
        && !value.starts_with('.')
        && !value.chars().any(char::is_control)
        && !value.contains(['/', '\\', '\0'])
}

fn valid_wifi_password(value: &str) -> bool {
    (8..=63).contains(&value.len()) && value.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
}

fn valid_network_ipv4(value: &str) -> bool {
    value.parse::<Ipv4Addr>().is_ok_and(|address| {
        !address.is_unspecified()
            && !address.is_loopback()
            && !address.is_multicast()
            && !address.is_broadcast()
    })
}

fn valid_network_ip(value: &str) -> bool {
    value
        .parse::<std::net::IpAddr>()
        .is_ok_and(|address| !address.is_unspecified() && !address.is_multicast())
}

fn valid_hex_field(raw: &str, minimum: usize) -> Option<String> {
    let value = raw.trim().to_ascii_lowercase();
    (value.len() >= minimum && value.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(value)
}

/// One persistent DHCPv4 client identifier per installation. The DHCP server
/// keys the lease on this identifier, so the IPv4 address stays stable even
/// when a network adapter has no fixed hardware MAC.
fn persistent_dhcp_client_id(config: &Config) -> String {
    let path = config.state_dir.join("dhcp-client-id");
    if let Ok(raw) = std::fs::read_to_string(&path)
        && let Some(value) = valid_hex_field(&raw, 12)
    {
        return value;
    }
    let machine = std::fs::read_to_string(config.state_dir.join("machine-id"))
        .or_else(|_| std::fs::read_to_string("/etc/machine-id"))
        .ok()
        .and_then(|raw| valid_hex_field(&raw, 32));
    let value = match machine {
        Some(machine) => format!("01{}", &machine[..12]),
        None => {
            let mut bytes = [0_u8; 6];
            let random = std::fs::File::open("/dev/urandom")
                .and_then(|mut file| file.read_exact(&mut bytes))
                .is_ok();
            if random {
                let mut value = String::from("01");
                for byte in bytes {
                    value.push_str(&format!("{byte:02x}"));
                }
                value
            } else {
                "01000000000000".to_owned()
            }
        }
    };
    let _ = std::fs::create_dir_all(&config.state_dir);
    if let Err(error) = atomic_write(&path, format!("{value}\n").as_bytes(), 0o644) {
        eprintln!("host config: could not persist DHCP client id: {error}");
    }
    value
}

fn persisted_last_ipv4(config: &Config) -> Option<String> {
    let raw = std::fs::read_to_string(config.state_dir.join("last-ipv4")).ok()?;
    let value = raw.trim().to_owned();
    valid_network_ipv4(&value).then_some(value)
}

fn apply_wired_config(config: &Config, value: &serde_json::Value) -> Result<(), String> {
    let interface = value
        .get("interface")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    if !valid_interface(interface) {
        return Err("invalid interface".into());
    }
    let mode = value
        .get("mode")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let mut lines = vec![
        "# Managed by rumahl OS Settings.".to_owned(),
        "[Match]".to_owned(),
        format!("Name={interface}"),
        String::new(),
        "[Network]".to_owned(),
    ];
    match mode {
        "auto" => {
            let client_id = persistent_dhcp_client_id(config);
            lines.push("DHCP=yes".to_owned());
            lines.push("IPv6PrivacyExtensions=false".to_owned());
            lines.push("IPv6LinkLocalAddressGenerationMode=eui64".to_owned());
            lines.push(String::new());
            lines.push("[DHCPv4]".to_owned());
            lines.push(format!("ClientIdentifier=0x{client_id}"));
            lines.push("SendHostname=no".to_owned());
            if let Some(address) = persisted_last_ipv4(config) {
                lines.push(format!("RequestAddress={address}"));
            }
            lines.push(String::new());
            lines.push("[DHCPv6]".to_owned());
            lines.push("DUIDType=link-layer".to_owned());
            lines.push("SendHostname=no".to_owned());
        }
        "static" => {
            let address = value
                .get("address")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let prefix = value
                .get("prefix")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            if !valid_network_ipv4(address) || !(1..=32).contains(&prefix) {
                return Err("invalid static address".into());
            }
            lines.push("DHCP=no".to_owned());
            lines.push(format!("Address={address}/{prefix}"));
            if let Some(gateway) = value
                .get("gateway")
                .and_then(serde_json::Value::as_str)
                .filter(|gateway| !gateway.is_empty())
            {
                if !valid_network_ipv4(gateway) {
                    return Err("invalid gateway".into());
                }
                lines.push(format!("Gateway={gateway}"));
            }
            if let Some(dns) = value.get("dns") {
                let Some(servers) = dns.as_array() else {
                    return Err("invalid dns servers".into());
                };
                if servers.len() > 3 {
                    return Err("too many dns servers".into());
                }
                let mut unique: Vec<String> = Vec::new();
                for server in servers {
                    let Some(server) = server.as_str() else {
                        return Err("invalid dns server".into());
                    };
                    if !valid_network_ip(server) {
                        return Err("invalid dns server".into());
                    }
                    if !unique.iter().any(|entry| entry == server) {
                        unique.push(server.to_owned());
                    }
                }
                if !unique.is_empty() {
                    lines.push(format!("DNS={}", unique.join(" ")));
                }
            }
        }
        _ => return Err("invalid network mode".into()),
    }
    lines.push(String::new());
    let name = format!("10-rumahl-{interface}.network");
    let body = lines.join("\n");
    // Durable copy on the data volume plus the runtime copy read by
    // systemd-networkd. /etc is read-only on the appliance root filesystem.
    std::fs::create_dir_all(&config.network_dir).map_err(|error| error.to_string())?;
    atomic_write(&config.network_dir.join(&name), body.as_bytes(), 0o644)
        .map_err(|error| error.to_string())?;
    std::fs::create_dir_all(&config.network_runtime_dir).map_err(|error| error.to_string())?;
    atomic_write(
        &config.network_runtime_dir.join(&name),
        body.as_bytes(),
        0o644,
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

fn apply_wifi_profile(config: &Config, value: &serde_json::Value) -> Result<(), String> {
    let ssid = value
        .get("ssid")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    if !valid_ssid(ssid) {
        return Err("invalid ssid".into());
    }
    let security = value
        .get("security")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let hidden = value
        .get("hidden")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let mut lines: Vec<String> = Vec::new();
    let extension = match security {
        "psk" => {
            let password = value
                .get("password")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if !valid_wifi_password(password) {
                return Err("invalid wifi password".into());
            }
            lines.push("[Security]".to_owned());
            lines.push(format!("Passphrase={password}"));
            lines.push(String::new());
            lines.push("[Settings]".to_owned());
            lines.push("AutoConnect=true".to_owned());
            if hidden {
                lines.push("Hidden=true".to_owned());
            }
            "psk"
        }
        "open" => {
            lines.push("[Settings]".to_owned());
            lines.push("AutoConnect=true".to_owned());
            if hidden {
                lines.push("Hidden=true".to_owned());
            }
            "open"
        }
        _ => return Err("invalid wifi security".into()),
    };
    lines.push(String::new());
    std::fs::create_dir_all(&config.iwd_dir).map_err(|error| error.to_string())?;
    let opposite = if extension == "psk" { "open" } else { "psk" };
    let _ = std::fs::remove_file(config.iwd_dir.join(format!("{ssid}.{opposite}")));
    let path = config.iwd_dir.join(format!("{ssid}.{extension}"));
    atomic_write(&path, lines.join("\n").as_bytes(), 0o600).map_err(|error| error.to_string())
}

fn forget_wifi_profile(config: &Config, value: &serde_json::Value) -> Result<(), String> {
    let ssid = value
        .get("ssid")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    if !valid_ssid(ssid) {
        return Err("invalid ssid".into());
    }
    for extension in ["psk", "open"] {
        let _ = std::fs::remove_file(config.iwd_dir.join(format!("{ssid}.{extension}")));
    }
    Ok(())
}

fn network_settings_value(config: &Config) -> serde_json::Value {
    let mut wired = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&config.network_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(interface) = name
                .strip_prefix("10-rumahl-")
                .and_then(|value| value.strip_suffix(".network"))
            else {
                continue;
            };
            if !valid_interface(interface) {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            let mut mode = "auto";
            let mut address = None;
            let mut gateway = None;
            let mut dns: Vec<String> = Vec::new();
            for line in content.lines() {
                let line = line.trim();
                if let Some(value) = line.strip_prefix("DHCP=") {
                    if value == "no" {
                        mode = "static";
                    }
                } else if let Some(value) = line.strip_prefix("Address=") {
                    address = Some(value.to_owned());
                } else if let Some(value) = line.strip_prefix("Gateway=") {
                    gateway = Some(value.to_owned());
                } else if let Some(value) = line.strip_prefix("DNS=") {
                    dns = value.split_whitespace().map(str::to_owned).collect();
                }
            }
            if mode == "static" {
                let Some(cidr) = address else { continue };
                let Some((ip, prefix)) = cidr.split_once('/') else {
                    continue;
                };
                let Ok(prefix) = prefix.parse::<u8>() else {
                    continue;
                };
                if !valid_network_ipv4(ip) || !(1..=32).contains(&prefix) {
                    continue;
                }
                wired.push(serde_json::json!({
                    "interface": interface,
                    "mode": "static",
                    "address": ip,
                    "prefix": prefix,
                    "gateway": gateway,
                    "dns": dns,
                }));
            } else {
                wired.push(serde_json::json!({
                    "interface": interface,
                    "mode": "auto",
                    "address": null,
                    "prefix": null,
                    "gateway": null,
                    "dns": [],
                }));
            }
        }
    }
    wired.sort_by(|left, right| {
        left["interface"]
            .as_str()
            .unwrap_or("")
            .cmp(right["interface"].as_str().unwrap_or(""))
    });

    let mut wifi = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&config.iwd_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let (ssid, security) = if let Some(ssid) = name.strip_suffix(".psk") {
                (ssid, "psk")
            } else if let Some(ssid) = name.strip_suffix(".open") {
                (ssid, "open")
            } else {
                continue;
            };
            if !valid_ssid(ssid) {
                continue;
            }
            let hidden = std::fs::read_to_string(entry.path())
                .map(|content| content.lines().any(|line| line.trim() == "Hidden=true"))
                .unwrap_or(false);
            wifi.push(serde_json::json!({
                "ssid": ssid,
                "security": security,
                "hidden": hidden,
            }));
        }
    }
    wifi.sort_by(|left, right| {
        left["ssid"]
            .as_str()
            .unwrap_or("")
            .cmp(right["ssid"].as_str().unwrap_or(""))
    });

    serde_json::json!({ "ok": true, "wired": wired, "wifi": wifi })
}

/// Record the stop intent where the platform service can read it before the
/// service is stopped by systemd. The file is world-readable (not secret) so
/// the unprivileged platform service can distinguish restart from power-off.
fn write_lifecycle_intent(config: &Config, intent: &str) -> Result<(), String> {
    let directory = &config.platform_state_dir;
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let temporary = directory.join(format!(".lifecycle-{}", std::process::id()));
    std::fs::write(&temporary, intent.as_bytes()).map_err(|error| error.to_string())?;
    std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o644))
        .map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, directory.join("lifecycle")).map_err(|error| error.to_string())
}

fn system_power(
    config: &Config,
    state: &Arc<Mutex<State>>,
    intent: &str,
    verb: &str,
    error_code: &str,
) -> serde_json::Value {
    use std::sync::atomic::{AtomicBool, Ordering};
    static SYSTEM_POWER_RUNNING: AtomicBool = AtomicBool::new(false);
    if SYSTEM_POWER_RUNNING.swap(true, Ordering::AcqRel) {
        return serde_json::json!({ "ok": true });
    }
    if let Err(error) = write_lifecycle_intent(config, intent) {
        SYSTEM_POWER_RUNNING.store(false, Ordering::Release);
        return serde_json::json!({ "ok": false, "error": error_code, "detail": error });
    }
    if let Err(error) = write_host_lifecycle(config, intent) {
        let _ = std::fs::remove_file(config.platform_state_dir.join("lifecycle"));
        SYSTEM_POWER_RUNNING.store(false, Ordering::Release);
        return serde_json::json!({ "ok": false, "error": error_code, "detail": error.to_string() });
    }
    // Keep the state lock out of the background thread; the host broker keeps
    // serving requests (config/recovery pages) while apps stop.
    let _ = state;
    let worker_verb = verb.to_owned();
    let _ = error_code;
    let worker = std::thread::Builder::new()
        .name("system-power".into())
        .spawn(move || {
            let started = Instant::now();
            // Give the platform gateway a moment to deliver its lifecycle event
            // and let browsers enter the clean recovery handover screen.
            std::thread::sleep(Duration::from_millis(700));
            stop_apps_for_power();
            unsafe {
                libc::sync();
            }
            let minimum_display = Duration::from_millis(2400);
            if let Some(remaining) = minimum_display.checked_sub(started.elapsed()) {
                std::thread::sleep(remaining);
            }
            if let Err(error) = run_command("/usr/bin/systemctl", &[&worker_verb, "--no-block"]) {
                eprintln!("host config: {worker_verb} failed: {error}");
            }
        });
    if worker.is_err() {
        let _ = write_host_lifecycle(config, "starting");
        let _ = std::fs::remove_file(config.platform_state_dir.join("lifecycle"));
        SYSTEM_POWER_RUNNING.store(false, Ordering::Release);
        return serde_json::json!({ "ok": false, "error": error_code, "detail": "power worker unavailable" });
    }
    serde_json::json!({ "ok": true })
}

fn stop_apps_for_power() {
    // Stop the supervisor first so no new app starts while running apps exit;
    // then ask Docker to stop every managed container with its normal grace
    // period, and finally stop the engine cleanly before the OS halts.
    let _ = run_command_timeout(
        "/usr/bin/systemctl",
        &["stop", "rumahl-runtime-supervisor.service"],
        Duration::from_secs(20),
    );
    let containers = Command::new("/usr/bin/docker")
        .args(["ps", "-q", "--filter", "label=com.rumahl.managed"])
        .env_clear()
        .env(
            "PATH",
            "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
        )
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| {
            String::from_utf8_lossy(&output.stdout)
                .split_whitespace()
                .filter(|id| {
                    !id.is_empty()
                        && id.len() <= 128
                        && id.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if !containers.is_empty() {
        let arguments: Vec<String> = ["stop", "--time", "20"]
            .into_iter()
            .map(str::to_owned)
            .chain(containers)
            .collect();
        let _ = run_command_owned_timeout("/usr/bin/docker", &arguments, Duration::from_secs(35));
    }
    let _ = run_command_timeout(
        "/usr/bin/systemctl",
        &["stop", "docker.service", "docker.socket"],
        Duration::from_secs(25),
    );
}

fn run_command_timeout(
    program: &str,
    arguments: &[&str],
    timeout: Duration,
) -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<String> = arguments.iter().map(|value| (*value).to_owned()).collect();
    run_command_owned_timeout(program, &arguments, timeout)
}

fn run_command_owned_timeout(
    program: &str,
    arguments: &[String],
    timeout: Duration,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut child = Command::new(program)
        .args(arguments)
        .env_clear()
        .env(
            "PATH",
            "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            if status.success() {
                return Ok(());
            }
            return Err(format!("{program} exited with {status}").into());
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{program} timed out").into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn restart_network_services() -> Result<(), String> {
    run_command(
        "/usr/bin/systemctl",
        &["restart", "systemd-networkd.service"],
    )
    .map_err(|error| error.to_string())?;
    let _ = run_command(
        "/usr/bin/systemctl",
        &["try-restart", "systemd-resolved.service"],
    );
    Ok(())
}

fn restart_wifi_services() -> Result<(), String> {
    let _ = run_command("/usr/bin/systemctl", &["try-restart", "iwd.service"]);
    restart_network_services()
}

fn parse_args(
    arguments: impl IntoIterator<Item = std::ffi::OsString>,
) -> Result<Config, Box<dyn std::error::Error>> {
    let mut socket = None;
    let mut state_dir = None;
    let mut app_conf_dir = None;
    let mut ports_file = None;
    let mut tls_dir = None;
    let mut ca_dir = None;
    let mut hosts_file = None;
    let mut ips_file = None;
    let mut system_update = None;
    let mut update_dir = None;
    let mut apps_root = None;
    let mut network_dir = None;
    let mut network_runtime_dir = None;
    let mut iwd_dir = None;
    let mut platform_user = None;
    let mut platform_state_dir = None;
    let mut socket_group = Some("rumahl-runtime-control".to_owned());
    let mut arguments = arguments.into_iter();

    while let Some(option) = arguments.next() {
        let option = option.to_str().ok_or("non-UTF-8 option")?;
        let value = arguments.next().ok_or("missing option value")?;
        match option {
            "--socket" => socket = Some(PathBuf::from(value)),
            "--state-dir" => state_dir = Some(PathBuf::from(value)),
            "--app-conf-dir" => app_conf_dir = Some(PathBuf::from(value)),
            "--ports-file" => ports_file = Some(PathBuf::from(value)),
            "--tls-dir" => tls_dir = Some(PathBuf::from(value)),
            "--ca-dir" => ca_dir = Some(PathBuf::from(value)),
            "--hosts-file" => hosts_file = Some(PathBuf::from(value)),
            "--ips-file" => ips_file = Some(PathBuf::from(value)),
            "--system-update" => system_update = Some(PathBuf::from(value)),
            "--update-dir" => update_dir = Some(PathBuf::from(value)),
            "--apps-root" => apps_root = Some(PathBuf::from(value)),
            "--network-dir" => network_dir = Some(PathBuf::from(value)),
            "--network-runtime-dir" => network_runtime_dir = Some(PathBuf::from(value)),
            "--iwd-dir" => iwd_dir = Some(PathBuf::from(value)),
            "--platform-state-dir" => platform_state_dir = Some(PathBuf::from(value)),
            "--platform-user" => {
                platform_user = Some(value.into_string().map_err(|_| "non-UTF-8 platform user")?);
            }
            "--socket-group" => {
                socket_group = Some(value.into_string().map_err(|_| "non-UTF-8 socket group")?);
            }
            _ => return Err(format!("unknown option {option}").into()),
        }
    }

    let socket = socket.ok_or("missing --socket")?;
    if !socket.is_absolute() {
        return Err("--socket must be absolute".into());
    }
    let platform_user = platform_user.ok_or("missing --platform-user")?;
    let platform_uid = uid_for_user(&platform_user).ok_or("unknown platform user")?;
    let socket_gid = socket_group.as_deref().and_then(gid_for_group);

    let state_dir = state_dir.ok_or("missing --state-dir")?;
    Ok(Config {
        socket,
        update_dir: update_dir.unwrap_or_else(|| state_dir.join("system-updates")),
        apps_root: apps_root.unwrap_or_else(|| PathBuf::from("/apps")),
        state_dir,
        app_conf_dir: app_conf_dir.ok_or("missing --app-conf-dir")?,
        ports_file: ports_file.ok_or("missing --ports-file")?,
        tls_dir: tls_dir.ok_or("missing --tls-dir")?,
        ca_dir: ca_dir.ok_or("missing --ca-dir")?,
        hosts_file: hosts_file.ok_or("missing --hosts-file")?,
        ips_file: ips_file.ok_or("missing --ips-file")?,
        system_update: system_update
            .unwrap_or_else(|| PathBuf::from("/usr/lib/rumahl/system-update")),
        network_dir: network_dir.unwrap_or_else(|| PathBuf::from("/var/lib/rumahl-host/network")),
        network_runtime_dir: network_runtime_dir
            .unwrap_or_else(|| PathBuf::from("/run/systemd/network")),
        iwd_dir: iwd_dir.unwrap_or_else(|| PathBuf::from("/var/lib/iwd")),
        platform_state_dir: platform_state_dir.unwrap_or_else(|| PathBuf::from("/var/lib/rumahl")),
        platform_uid,
        socket_gid,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config(directory: &Path) -> Config {
        let hosts_file = directory.join("hosts");
        std::fs::write(&hosts_file, "device.example\n").unwrap();
        Config {
            socket: directory.join("control.sock"),
            state_dir: directory.join("state"),
            app_conf_dir: directory.join("app-conf"),
            ports_file: directory.join("ports.json"),
            tls_dir: directory.join("tls"),
            ca_dir: directory.join("ca"),
            hosts_file,
            ips_file: directory.join("ips"),
            system_update: directory.join("system-update"),
            update_dir: directory.join("updates"),
            apps_root: directory.join("apps"),
            network_dir: directory.join("network"),
            network_runtime_dir: directory.join("network-runtime"),
            iwd_dir: directory.join("iwd"),
            platform_state_dir: directory.join("platform-state"),
            platform_uid: 0,
            socket_gid: None,
        }
    }

    #[test]
    fn update_status_preserves_helper_errors() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let config = test_config(directory.path());
        std::fs::create_dir_all(&config.state_dir).unwrap();
        let helper = config.system_update.clone();
        std::fs::write(
            &helper,
            "#!/bin/sh\nprintf '%s\\n' '{\"ok\":false,\"error\":\"unsupported\"}'\n",
        )
        .unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
        let status = system_update_status(&config);
        assert_eq!(status["ok"], false);
        assert_eq!(status["error"], "unsupported");
    }

    #[test]
    fn power_intent_is_readable_for_the_platform_service() {
        let directory = tempfile::tempdir().unwrap();
        let config = test_config(directory.path());
        write_lifecycle_intent(&config, "shutting-down").unwrap();
        let path = config.platform_state_dir.join("lifecycle");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "shutting-down");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o644
        );
    }

    #[test]
    fn linux_login_usernames_are_validated() {
        for good in ["admin", "alice", "a.b-c_1"] {
            assert!(valid_linux_username(good), "{good}");
        }
        for bad in ["", "Admin", "../root", "a/b", "-bad", "root\n", "a b"] {
            assert!(!valid_linux_username(bad), "{bad}");
        }
    }

    #[test]
    fn device_hostname_validation_is_strict() {
        for good in ["rumahl", "device-1", "a"] {
            assert!(valid_device_hostname(good), "{good}");
        }
        for bad in [
            "",
            "-bad",
            "bad-",
            "Bad",
            "a.b",
            "host name",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ] {
            assert!(!valid_device_hostname(bad), "{bad}");
        }
    }

    #[test]
    fn upstream_config_proxies_container_and_hides_frame_options() {
        let directory = tempfile::tempdir().unwrap();
        let config = test_config(directory.path());
        std::fs::write(config.ips_file.clone(), "192.0.2.10\n").unwrap();
        std::fs::create_dir_all(&config.state_dir).unwrap();
        std::fs::create_dir_all(&config.app_conf_dir).unwrap();
        let mut state = State::default();
        let installation = "01a27aee-c2f3-76a2-9705-e6b67fc6e891";
        let header_token = "a".repeat(64);
        set_upstream_with_header(
            &config,
            &mut state,
            installation,
            "172.19.0.2",
            8123,
            Some(ProxyHeader {
                name: "X-Hermes-Session-Token".to_owned(),
                value: header_token.clone(),
            }),
        )
        .unwrap();
        let port = state.ports[installation];
        let http_port = state.http_ports[installation];
        assert_ne!(port, http_port);
        let conf =
            std::fs::read_to_string(config.app_conf_dir.join(format!("{port}.conf"))).unwrap();
        assert!(conf.contains(&format!("server_name {installation}.apps.device.example;")));
        assert!(conf.contains("listen 80;"));
        assert!(conf.contains("listen 443 ssl;"));
        assert!(conf.contains(&format!("listen {http_port};")));
        assert!(conf.contains(&format!("listen {port} ssl;")));
        assert!(conf.contains("proxy_pass http://172.19.0.2:8123;"));
        assert!(conf.contains(&format!(
            "proxy_set_header X-Hermes-Session-Token {header_token};"
        )));
        assert!(conf.contains("auth_request /_rumahl/authorize;"));
        assert!(conf.contains("proxy_hide_header X-Frame-Options;"));
        assert!(conf.contains("proxy_hide_header Content-Security-Policy;"));
        assert!(conf.contains("proxy_hide_header Cross-Origin-Resource-Policy;"));
        assert!(conf.contains("add_header Content-Security-Policy \"frame-ancestors 'self' https://device.example http://device.example https://192.0.2.10 http://192.0.2.10\" always;"));
        assert!(conf.contains("error_page 403 = @rumahl_app_forbidden;"));
        assert!(conf.contains("location @rumahl_app_forbidden"));
        assert!(conf.contains("rumahl:app-error"));
        assert!(conf.contains("client_max_body_size 0;"));
        assert!(conf.contains("proxy_set_header Upgrade $http_upgrade;"));
        assert!(conf.contains("proxy_set_header X-User-Id \"\";"));
        assert!(conf.contains("proxy_set_header X-Forwarded-For \"\";"));
        assert!(conf.contains("proxy_set_header X-Forwarded-Proto $scheme;"));
        assert!(conf.contains("sub_filter '</head>'"));
        assert!(conf.contains("alias /usr/share/rumahl/app-file-bridge.js;"));
        let published: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&config.ports_file).unwrap()).unwrap();
        assert_eq!(published["ports"][installation], port as u64);
        assert_eq!(published["httpPorts"][installation], http_port as u64);
        assert_eq!(published["upstreams"][installation], "172.19.0.2:8123");
        let loaded = load_state(&config).unwrap();
        assert_eq!(
            loaded.upstreams.get(installation),
            state.upstreams.get(installation)
        );
        release(&config, &mut state, installation).unwrap();
        assert!(!state.ports.contains_key(installation));
        assert!(!state.upstreams.contains_key(installation));
        assert!(!config.app_conf_dir.join(format!("{port}.conf")).exists());
    }

    #[test]
    fn web_redirect_setting_persists_and_rewrites_nginx_configs() {
        let directory = tempfile::tempdir().unwrap();
        let config = test_config(directory.path());
        std::fs::create_dir_all(&config.state_dir).unwrap();
        std::fs::create_dir_all(&config.app_conf_dir).unwrap();
        let mut state = State::default();
        let installation = "01a27aee-c2f3-76a2-9705-e6b67fc6e891";
        set_upstream(&config, &mut state, installation, "172.19.0.2", 8123).unwrap();
        let port = state.ports[installation];
        let conf_path = config.app_conf_dir.join(format!("{port}.conf"));
        assert!(
            !std::fs::read_to_string(&conf_path)
                .unwrap()
                .contains("$scheme = http")
        );

        state.redirect_http_to_https = true;
        save_state(&config, &state).unwrap();
        write_http_redirect(&config, &state).unwrap();
        write_all_app_confs(&config, &state).unwrap();
        let include = std::fs::read_to_string(
            config
                .app_conf_dir
                .with_file_name("rumahl-http-redirect.inc"),
        )
        .unwrap();
        assert!(include.contains("if ($scheme = http) { return 301 https://$host$request_uri; }"));
        let conf = std::fs::read_to_string(&conf_path).unwrap();
        assert!(conf.contains("if ($scheme = http) { return 301 https://$host$request_uri; }"));
        assert!(conf.contains(&format!(
            "if ($scheme = http) {{ return 301 https://$host:{port}$request_uri; }}"
        )));
        let loaded = load_state(&config).unwrap();
        assert!(loaded.redirect_http_to_https);

        state.redirect_http_to_https = false;
        save_state(&config, &state).unwrap();
        write_http_redirect(&config, &state).unwrap();
        write_all_app_confs(&config, &state).unwrap();
        assert!(
            !std::fs::read_to_string(&conf_path)
                .unwrap()
                .contains("$scheme = http")
        );
        assert!(!load_state(&config).unwrap().redirect_http_to_https);

        write_host_lifecycle(&config, "restarting").unwrap();
        let lifecycle =
            std::fs::read_to_string(config.app_conf_dir.with_file_name("rumahl-lifecycle.json"))
                .unwrap();
        assert!(lifecycle.contains("\"restarting\""));
    }

    #[test]
    fn proxy_header_names_and_values_are_strict() {
        assert!(proxy_header_from_json(None).unwrap().is_none());
        assert!(
            proxy_header_from_json(Some(&serde_json::json!({
                "name": "X-Hermes-Session-Token",
                "value": "a".repeat(64),
            })))
            .unwrap()
            .is_some()
        );
        assert!(
            proxy_header_from_json(Some(&serde_json::json!({
                "name": "X-Forwarded-For",
                "value": "a".repeat(64),
            })))
            .is_err()
        );
        assert!(
            proxy_header_from_json(Some(&serde_json::json!({
                "name": "X-Hermes-Session-Token",
                "value": "not-a-token",
            })))
            .is_err()
        );
    }

    #[test]
    fn dynamic_app_ports_reserve_platform_service_port_assignments() {
        let directory = tempfile::tempdir().unwrap();
        let config = test_config(directory.path());
        std::fs::create_dir_all(&config.platform_state_dir).unwrap();
        std::fs::write(
            config.platform_state_dir.join("app-service-ports.json"),
            br#"{"portsVersion":1,"apps":{"01990000-0000-7000-8000-000000000001":{"main:53":{"auto":20000,"manual":53},"main:3000":{"auto":20001}}}}"#,
        )
        .unwrap();
        let reserved = platform_service_ports(&config);
        assert!(reserved.contains(&20000));
        assert!(reserved.contains(&20001));
        assert!(reserved.contains(&53));
    }

    #[test]
    fn upstream_must_be_a_private_non_loopback_address() {
        let directory = tempfile::tempdir().unwrap();
        let config = test_config(directory.path());
        std::fs::create_dir_all(&config.state_dir).unwrap();
        let mut state = State::default();
        let installation = "01a27aee-c2f3-76a2-9705-e6b67fc6e891";
        for (host, port) in [
            ("8.8.8.8", 8080),
            ("127.0.0.1", 8080),
            ("172.19.0.2", 0),
            ("not-an-address", 8080),
        ] {
            assert!(set_upstream(&config, &mut state, installation, host, port).is_err());
        }
        assert!(state.ports.is_empty());
        assert!(state.upstreams.is_empty());
        // A container web UI may listen on a privileged in-container port
        // (Nginx Proxy Manager uses 81); the proxy forwards to the private
        // container address and does not bind that port on the host.
        set_upstream(&config, &mut state, installation, "172.19.0.2", 81).unwrap();
        assert_eq!(
            state
                .upstreams
                .get(installation)
                .map(|upstream| upstream.port),
            Some(81)
        );
        let saved = load_state(&config).unwrap();
        assert_eq!(
            saved
                .upstreams
                .get(installation)
                .map(|upstream| upstream.port),
            Some(81)
        );
    }

    #[test]
    fn state_without_upstream_keeps_platform_proxy() {
        let directory = tempfile::tempdir().unwrap();
        let config = test_config(directory.path());
        std::fs::create_dir_all(&config.state_dir).unwrap();
        std::fs::create_dir_all(&config.app_conf_dir).unwrap();
        let mut state = State::default();
        let installation = "01a27aee-c2f3-76a2-9705-e6b67fc6e891";
        assert_eq!(
            allocate(&config, &mut state, installation).unwrap(),
            state.ports[installation]
        );
        let port = state.ports[installation];
        let conf =
            std::fs::read_to_string(config.app_conf_dir.join(format!("{port}.conf"))).unwrap();
        assert!(conf.contains("proxy_pass http://rumahl_platform;"));
        assert!(!conf.contains("auth_request"));
        assert!(!conf.contains("server_name 01a27aee"));
    }

    #[test]
    fn wired_network_settings_write_and_read_systemd_networkd_files() {
        let directory = tempfile::tempdir().unwrap();
        let config = test_config(directory.path());
        std::fs::create_dir_all(&config.network_dir).unwrap();
        apply_wired_config(
            &config,
            &serde_json::json!({
                "interface": "eth0", "mode": "auto"
            }),
        )
        .unwrap();
        let file = config.network_dir.join("10-rumahl-eth0.network");
        let content = std::fs::read_to_string(&file).unwrap();
        assert!(content.contains("Name=eth0"));
        assert!(content.contains("DHCP=yes"));
        assert!(content.contains("ClientIdentifier=0x01"));
        assert!(content.contains("SendHostname=no"));
        assert!(content.contains("IPv6PrivacyExtensions=false"));

        apply_wired_config(
            &config,
            &serde_json::json!({
                "interface": "eth0",
                "mode": "static",
                "address": "192.168.1.50",
                "prefix": 24,
                "gateway": "192.168.1.1",
                "dns": ["1.1.1.1", "9.9.9.9", "1.1.1.1"]
            }),
        )
        .unwrap();
        let content = std::fs::read_to_string(&file).unwrap();
        assert!(content.contains("DHCP=no"));
        assert!(content.contains("Address=192.168.1.50/24"));
        assert!(content.contains("Gateway=192.168.1.1"));
        assert!(content.contains("DNS=1.1.1.1 9.9.9.9"));
        let settings = network_settings_value(&config);
        assert_eq!(settings["wired"][0]["interface"], "eth0");
        assert_eq!(settings["wired"][0]["mode"], "static");
        assert_eq!(settings["wired"][0]["address"], "192.168.1.50");
        assert_eq!(settings["wired"][0]["prefix"], 24);
        assert_eq!(
            settings["wired"][0]["dns"],
            serde_json::json!(["1.1.1.1", "9.9.9.9"])
        );
    }

    #[test]
    fn invalid_network_settings_never_escape_managed_paths() {
        let directory = tempfile::tempdir().unwrap();
        let config = test_config(directory.path());
        for value in [
            serde_json::json!({"interface": "../eth0", "mode": "auto"}),
            serde_json::json!({"interface": "lo", "mode": "auto"}),
            serde_json::json!({"interface": "eth0", "mode": "static", "address": "999.1.1.1", "prefix": 24}),
            serde_json::json!({"interface": "eth0", "mode": "static", "address": "192.168.1.50", "prefix": 33}),
            serde_json::json!({"interface": "eth0", "mode": "static", "address": "192.168.1.50", "prefix": 24, "dns": ["1.1.1.1", "2.2.2.2", "3.3.3.3", "4.4.4.4"]}),
            serde_json::json!({"interface": "eth0", "mode": "bridge"}),
        ] {
            assert!(apply_wired_config(&config, &value).is_err(), "{value}");
        }
        assert!(
            !config.network_dir.exists()
                || std::fs::read_dir(&config.network_dir)
                    .unwrap()
                    .next()
                    .is_none()
        );
    }

    #[test]
    fn app_storage_usage_measures_unreadable_container_trees_and_rejects_bad_ids() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let config = test_config(directory.path());
        let app = config.apps_root.join("com.rumahl.immich");
        std::fs::create_dir_all(app.join("private")).unwrap();
        std::fs::write(app.join("private/db.bin"), vec![0_u8; 4096]).unwrap();
        std::fs::write(app.join("top.txt"), b"hello").unwrap();
        std::fs::set_permissions(
            app.join("private/db.bin"),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        std::fs::set_permissions(app.join("private"), std::fs::Permissions::from_mode(0o700))
            .unwrap();
        let usage = app_storage_usage(
            &config,
            &serde_json::json!({ "appId": "com.rumahl.immich" }),
        );
        assert_eq!(usage["ok"], true);
        assert_eq!(usage["bytes"], 4101);
        let missing = app_storage_usage(
            &config,
            &serde_json::json!({ "appId": "com.rumahl.missing" }),
        );
        assert_eq!(missing["ok"], true);
        assert_eq!(missing["bytes"], 0);
        for bad in ["", ".", "..", "../etc", "a/b", "bad id"] {
            let value = app_storage_usage(&config, &serde_json::json!({ "appId": bad }));
            assert_eq!(value["ok"], false, "{bad}");
        }
    }

    #[test]
    fn root_terminal_boot_token_must_be_exact() {
        assert!(recovery_boot_requested(
            "root=PARTUUID=x rumahl.slot=A rumahl.recovery=1 panic=10"
        ));
        assert!(!recovery_boot_requested(
            "root=PARTUUID=x rumahl.slot=A panic=10"
        ));
        assert!(!recovery_boot_requested(
            "root=PARTUUID=x rumahl.slot=A rumahl.recovery=10"
        ));
        assert!(!recovery_boot_requested(
            "rumahl.recovery=1x root=PARTUUID=x"
        ));
    }

    #[test]
    fn app_data_remove_deletes_container_owned_trees_and_rejects_bad_ids() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let config = test_config(directory.path());
        let app = config.apps_root.join("com.adguard.home.server");
        std::fs::create_dir_all(app.join("conf/private")).unwrap();
        std::fs::write(app.join("conf/private/AdGuardHome.yaml"), b"http: {}\n").unwrap();
        std::fs::set_permissions(
            app.join("conf/private"),
            std::fs::Permissions::from_mode(0o700),
        )
        .unwrap();
        std::fs::set_permissions(
            app.join("conf/private/AdGuardHome.yaml"),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        let removed = app_data_remove(
            &config,
            &serde_json::json!({ "appId": "com.adguard.home.server" }),
        );
        assert_eq!(removed["ok"], true);
        assert!(!app.exists());
        let missing = app_data_remove(
            &config,
            &serde_json::json!({ "appId": "com.adguard.home.server" }),
        );
        assert_eq!(missing["ok"], true);
        for bad in ["", ".", "..", "../etc", "a/b", "bad id"] {
            let value = app_data_remove(&config, &serde_json::json!({ "appId": bad }));
            assert_eq!(value["ok"], false, "{bad}");
        }
    }

    #[test]
    fn wifi_profiles_store_secrets_and_never_return_them() {
        let directory = tempfile::tempdir().unwrap();
        let config = test_config(directory.path());
        apply_wifi_profile(&config, &serde_json::json!({
            "ssid": "Home Network", "security": "psk", "password": "correct horse battery", "hidden": true
        })).unwrap();
        let profile = config.iwd_dir.join("Home Network.psk");
        let content = std::fs::read_to_string(&profile).unwrap();
        assert!(content.contains("Passphrase=correct horse battery"));
        assert!(content.contains("AutoConnect=true"));
        assert!(content.contains("Hidden=true"));
        assert_eq!(
            std::fs::metadata(&profile).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let settings = network_settings_value(&config);
        assert_eq!(settings["wifi"][0]["ssid"], "Home Network");
        assert_eq!(settings["wifi"][0]["security"], "psk");
        assert!(!settings.to_string().contains("correct horse battery"));
        apply_wifi_profile(
            &config,
            &serde_json::json!({
                "ssid": "Home Network", "security": "open"
            }),
        )
        .unwrap();
        assert!(!profile.exists());
        assert!(config.iwd_dir.join("Home Network.open").exists());
        forget_wifi_profile(&config, &serde_json::json!({"ssid": "Home Network"})).unwrap();
        assert!(
            network_settings_value(&config)["wifi"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(
            apply_wifi_profile(
                &config,
                &serde_json::json!({
                    "ssid": "../etc", "security": "open"
                })
            )
            .is_err()
        );
        assert!(
            apply_wifi_profile(
                &config,
                &serde_json::json!({
                    "ssid": "Home", "security": "psk", "password": "short"
                })
            )
            .is_err()
        );
    }
}
