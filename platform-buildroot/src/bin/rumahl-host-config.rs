//! Privileged host configuration broker.
//!
//! Runs as root and owns the device-lifecycle operations that the unprivileged
//! platform service must not perform:
//!
//! - allocate a dynamic app port and write the matching nginx server block,
//! - release it again,
//! - re-sign the device certificate with the current host names and IP SANs,
//! - apply a static network configuration and manage Wi-Fi through iwd.
//!
//! Requests are authenticated with SO_PEERCRED and accept only an installation
//! ID. Paths and commands are fixed in configuration and never come from the
//! client.
use std::collections::BTreeMap;
use std::ffi::CString;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// Store trust metadata is up to 256 KiB; interactive requests stay tiny.
const MAX_REQUEST: usize = 512 * 1024;
const MAX_DNS: usize = 3;
const MAX_SSID: usize = 32;
const MAX_PASSPHRASE: usize = 63;
/// Sorts before the default 20-wired.network, so it wins for one interface.
const NETWORK_FILE: &str = "10-rumahl-static.network";
const IWCTL: &str = "/usr/bin/iwctl";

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
    network_dir: PathBuf,
    iwd_dir: PathBuf,
    nft: PathBuf,
    docker: PathBuf,
    system_update: PathBuf,
    update_dir: PathBuf,
    store_root_keys: PathBuf,
    store_trust_dir: PathBuf,
    package_trust_store: PathBuf,
    store_catalog_keys: PathBuf,
    installer: PathBuf,
    installer_status_dir: PathBuf,
    platform_uid: u32,
    socket_gid: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppRoute {
    /// Public TLS port on the device IP, handled by nginx.
    public: u16,
    /// Private container address discovered by the runtime supervisor. `None`
    /// keeps the public port a static-app route back to the platform.
    upstream: Option<Upstream>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Upstream {
    host: String,
    port: u16,
}

#[derive(Default)]
struct State {
    routes: BTreeMap<String, AppRoute>,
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
        let state = state.lock().map_err(|_| "state lock poisoned")?;
        write_all_app_confs(&config, &state)?;
        publish_ports(&config, &state)?;
    }
    if let Err(error) = sync_egress(&config) {
        eprintln!("host config: app egress rules not updated: {error}");
    }
    if let Err(error) = refresh_tls(&config) {
        eprintln!("host config: TLS refresh skipped: {error}");
    }
    let _ = reload_nginx(&config);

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

    let response = match operation {
        "ports" => {
            let state = state.lock().map_err(|_| "state lock poisoned")?;
            serde_json::json!({
                "ok": true,
                "ports": public_ports(&state),
                "upstreams": upstream_ports(&state),
            })
        }
        "allocate" => {
            let installation = installation_arg(&value)?;
            let mut state = state.lock().map_err(|_| "state lock poisoned")?;
            match allocate(config, &mut state, &installation) {
                Ok(port) => serde_json::json!({ "ok": true, "port": port }),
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
            let mut state = state.lock().map_err(|_| "state lock poisoned")?;
            match set_upstream(config, &mut state, &installation, host, port) {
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
        "sync-egress" => {
            let synced = sync_egress(config).is_ok();
            serde_json::json!({ "ok": synced })
        }
        "storage-usage" => serde_json::json!({
            "ok": true,
            "directories": storage_usage(),
        }),
        "network" => {
            let interfaces = physical_interfaces();
            let network = load_network(config, &interfaces);
            serde_json::json!({
                "ok": true,
                "config": network_json(&network),
                "interfaces": interfaces,
            })
        }
        "network-set" => {
            let interfaces = physical_interfaces();
            match parse_network_request(&value, &interfaces) {
                Ok(network) => match apply_network(config, &network) {
                    Ok(()) => serde_json::json!({
                        "ok": true,
                        "config": network_json(&network),
                        "interfaces": interfaces,
                    }),
                    Err(error) => serde_json::json!({
                        "ok": false,
                        "error": "apply-failed",
                        "detail": error.to_string(),
                    }),
                },
                Err(code) => serde_json::json!({ "ok": false, "error": code }),
            }
        }
        "wifi" => wifi_state(&value),
        "wifi-scan" => {
            let interface = wifi_interface_arg(&value);
            match scan_wifi(interface.as_deref()) {
                Ok(()) => wifi_state(&value),
                Err(error) => serde_json::json!({
                    "ok": false,
                    "error": "wifi-scan-failed",
                    "detail": error.detail,
                }),
            }
        }
        "wifi-connect" => match connect_wifi(config, &value) {
            Ok(()) => wifi_state(&value),
            Err(error) => serde_json::json!({
                "ok": false,
                "error": error.code,
                "detail": error.detail,
            }),
        },
        "wifi-disconnect" => match disconnect_wifi(&value) {
            Ok(()) => wifi_state(&value),
            Err(error) => serde_json::json!({
                "ok": false,
                "error": error.code,
                "detail": error.detail,
            }),
        },
        "store-trust-install" => store_trust_install(config, &value),
        "store-catalog-verify" => store_catalog_verify(config, &value),
        "installer-status" => installer_status(config),
        "installer-start" => match installer_start(config, &value) {
            Ok(value) => value,
            Err(error) => serde_json::json!({
                "ok": false,
                "error": error.code,
                "detail": error.detail,
            }),
        },
        "system-update-status" => system_update_status(config),
        "system-update-apply" => match system_update_apply(config, &value) {
            Ok(value) => value,
            Err(error) => serde_json::json!({
                "ok": false,
                "error": error.code,
                "detail": error.detail,
            }),
        },
        "refresh-tls" => match refresh_tls(config) {
            Ok(()) => {
                // Host names may have changed; exact server_name blocks for
                // container app hosts must follow them.
                if let Ok(state) = state.lock() {
                    let _ = write_all_app_confs(config, &state);
                }
                let _ = reload_nginx(config);
                serde_json::json!({ "ok": true })
            }
            Err(error) => serde_json::json!({ "ok": false, "error": error.to_string() }),
        },
        _ => serde_json::json!({ "ok": false, "error": "unknown operation" }),
    };
    serde_json::to_writer(&mut stream, &response)?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    Ok(())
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

fn docker_private(host: Ipv4Addr) -> bool {
    let octets = host.octets();
    host.is_private() || (octets[0] == 100 && (64..=127).contains(&octets[1]))
}

fn reserve_public_port(used: &[u16]) -> io::Result<u16> {
    for _ in 0..64 {
        let listener = std::net::TcpListener::bind(("0.0.0.0", 0))?;
        let port = listener.local_addr()?.port();
        drop(listener);
        if port > 1023 && port != 443 && !used.contains(&port) {
            return Ok(port);
        }
    }
    Err(io::Error::other("no public app port available"))
}

fn allocate(config: &Config, state: &mut State, installation: &str) -> io::Result<u16> {
    if let Some(route) = state.routes.get(installation) {
        return Ok(route.public);
    }
    // The kernel picks a free port. Drop the listener before nginx reloads, so
    // nginx can bind it; the window is short and a collision simply retries.
    // Reserved (possibly not yet bound) upstream ports must stay free too.
    let used: Vec<u16> = state
        .routes
        .values()
        .flat_map(|route| {
            [
                Some(route.public),
                route.upstream.as_ref().map(|value| value.port),
            ]
        })
        .flatten()
        .collect();
    let port = reserve_public_port(&used)?;
    state.routes.insert(
        installation.to_owned(),
        AppRoute {
            public: port,
            upstream: None,
        },
    );
    write_app_conf(config, state, installation)?;
    save_state(config, state)?;
    publish_ports(config, state)?;
    let _ = reload_nginx(config);
    Ok(port)
}

fn set_upstream(
    config: &Config,
    state: &mut State,
    installation: &str,
    host: &str,
    port: u16,
) -> io::Result<()> {
    let address = host
        .parse::<Ipv4Addr>()
        .map_err(|_| io::Error::other("invalid upstream host"))?;
    if port <= 1023 || address.is_loopback() || !docker_private(address) {
        return Err(io::Error::other(
            "upstream must be a private container address",
        ));
    }
    if !state.routes.contains_key(installation) {
        allocate(config, state, installation)?;
    }
    let Some(route) = state.routes.get_mut(installation) else {
        return Err(io::Error::other("app route disappeared"));
    };
    let replacement = Upstream {
        host: host.to_owned(),
        port,
    };
    // Launch leases renew every 30 seconds; do not rewrite nginx when the
    // container kept its address.
    if route.upstream.as_ref() == Some(&replacement) {
        return Ok(());
    }
    route.upstream = Some(replacement);
    write_app_conf(config, state, installation)?;
    save_state(config, state)?;
    publish_ports(config, state)?;
    let _ = reload_nginx(config);
    Ok(())
}

fn release(config: &Config, state: &mut State, installation: &str) -> io::Result<()> {
    if let Some(route) = state.routes.remove(installation) {
        let _ = std::fs::remove_file(config.app_conf_dir.join(format!("{}.conf", route.public)));
        save_state(config, state)?;
        publish_ports(config, state)?;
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
    for installation in state.routes.keys() {
        write_app_conf(config, state, installation)?;
    }
    Ok(())
}

fn public_ports(state: &State) -> BTreeMap<String, u16> {
    state
        .routes
        .iter()
        .map(|(installation, route)| (installation.clone(), route.public))
        .collect()
}

fn upstream_ports(state: &State) -> BTreeMap<String, String> {
    state
        .routes
        .iter()
        .filter_map(|(installation, route)| {
            route.upstream.as_ref().map(|upstream| {
                (
                    installation.clone(),
                    format!("{}:{}", upstream.host, upstream.port),
                )
            })
        })
        .collect()
}

fn tls_head() -> &'static str {
    r#"    ssl_protocols TLSv1.2 TLSv1.3;
    access_log off;
    add_header Strict-Transport-Security "max-age=31536000" always;
    add_header X-Content-Type-Options nosniff always;
    add_header Origin-Agent-Cluster "?1" always;
"#
}

fn platform_location() -> &'static str {
    r#"    client_max_body_size 1k;
    location / {
        proxy_pass http://rumahl_platform;
        proxy_http_version 1.1;
        proxy_set_header Host $http_host;
        proxy_set_header Origin $http_origin;
        proxy_set_header Cookie "";
        proxy_set_header Authorization "";
        proxy_set_header Connection close;
        proxy_set_header X-User-Id "";
        proxy_set_header X-Session-Id "";
        proxy_set_header X-Forwarded-User "";
        proxy_buffering off;
        proxy_read_timeout 15s;
    }
"#
}

fn container_location(upstream: &Upstream) -> String {
    format!(
        r#"    client_max_body_size 64m;
    # The launch token is exchanged for an app-scoped cookie by the platform.
    # Every subsequent request, including absolute paths and POSTs, is
    # authorized against that cookie before it reaches the container.
    location = /_rumahl/authorize {{
        internal;
        proxy_pass http://rumahl_platform;
        proxy_pass_request_body off;
        proxy_set_header Content-Length "";
        proxy_set_header Host $http_host;
        proxy_set_header Cookie $http_cookie;
        proxy_set_header X-Original-URI $request_uri;
    }}
    location ^~ /launch/ {{
        proxy_pass http://rumahl_platform;
        proxy_http_version 1.1;
        proxy_set_header Host $http_host;
        proxy_set_header Cookie "";
        proxy_set_header Authorization "";
        proxy_set_header Connection close;
        proxy_set_header X-User-Id "";
        proxy_set_header X-Session-Id "";
        proxy_set_header X-Forwarded-User "";
        proxy_buffering off;
        proxy_read_timeout 15s;
    }}
    location / {{
        auth_request /_rumahl/authorize;
        # The OS bridge is the only clipboard path for app code. A container
        # app keeps a real origin, so it must not call navigator.clipboard
        # directly behind the permission check.
        proxy_hide_header Permissions-Policy;
        add_header Permissions-Policy "camera=(), microphone=(), geolocation=(), payment=(), usb=(), clipboard-read=(), clipboard-write=()" always;
        # Keep app cookies host-only; sibling app hosts share the parent
        # domain and must not receive a cookie another app set.
        proxy_cookie_domain ~.* $host;
        proxy_pass http://{upstream}:{upstream_port};
        proxy_http_version 1.1;
        proxy_set_header Host $http_host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $remote_addr;
        proxy_set_header X-Forwarded-Host $http_host;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $rumahl_connection;
        # Shell identity headers never cross into app code.
        proxy_set_header X-User-Id "";
        proxy_set_header X-Session-Id "";
        proxy_set_header X-Forwarded-User "";
        proxy_set_header Forwarded "";
        proxy_buffering off;
        proxy_request_buffering off;
        proxy_read_timeout 300s;
        proxy_send_timeout 300s;
    }}
"#,
        upstream = upstream.host,
        upstream_port = upstream.port,
    )
}

fn write_app_conf(config: &Config, state: &State, installation: &str) -> io::Result<()> {
    let Some(route) = state.routes.get(installation) else {
        return Ok(());
    };
    std::fs::create_dir_all(&config.app_conf_dir)?;
    let tls = config.tls_dir.display();
    let location = match route.upstream.as_ref() {
        Some(upstream) => container_location(upstream),
        None => platform_location().to_owned(),
    };
    let mut body = String::new();
    if route.upstream.is_some() {
        // Exact server_name blocks win over the wildcard app-host block in the
        // main nginx configuration.
        let names: Vec<String> = read_lines(&config.hosts_file)
            .into_iter()
            .filter(|host| valid_host(host))
            .map(|host| format!("{installation}.apps.{host}"))
            .collect();
        if !names.is_empty() {
            body.push_str(&format!(
                r#"server {{
    listen 443 ssl;
    server_name {names};
    ssl_certificate {tls}/fullchain.pem;
    ssl_certificate_key {tls}/key.pem;
{tls_head}{location}}}
"#,
                names = names.join(" "),
                tls = tls,
                tls_head = tls_head(),
                location = location,
            ));
        }
        body.push_str(&format!(
            r#"server {{
    listen {port} ssl;
    server_name _;
    ssl_certificate {tls}/fullchain.pem;
    ssl_certificate_key {tls}/key.pem;
{tls_head}{location}}}
"#,
            port = route.public,
            tls = tls,
            tls_head = tls_head(),
            location = location,
        ));
    } else {
        body.push_str(&format!(
            r#"server {{
    listen {port} ssl;
    server_name _;
    ssl_certificate {tls}/fullchain.pem;
    ssl_certificate_key {tls}/key.pem;
{tls_head}{location}}}
"#,
            port = route.public,
            tls = tls,
            tls_head = tls_head(),
            location = location,
        ));
    }
    atomic_write(
        &config.app_conf_dir.join(format!("{}.conf", route.public)),
        body.as_bytes(),
        0o600,
    )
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

/// The persisted network choice. The generated file is the source of truth
/// for systemd-networkd; this copy lets the web UI show what is configured
/// even before the address changes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct NetworkConfig {
    interface: String,
    mode: String,
    address: Option<String>,
    gateway: Option<String>,
    dns: Vec<String>,
}

fn network_json(network: &NetworkConfig) -> serde_json::Value {
    serde_json::json!({
        "interface": network.interface,
        "mode": network.mode,
        "address": network.address,
        "gateway": network.gateway,
        "dns": network.dns,
    })
}

fn network_state_path(config: &Config) -> PathBuf {
    config.state_dir.join("network.json")
}

/// The durable copy on the data disk. `/run` is cleared on every boot, so a
/// small root unit copies this file back into systemd-networkd's runtime
/// directory before the shell starts.
fn persistent_network_path(config: &Config) -> PathBuf {
    config.state_dir.join(NETWORK_FILE)
}

fn static_network_path(config: &Config) -> PathBuf {
    config.network_dir.join(NETWORK_FILE)
}

fn valid_interface_name(value: &str) -> bool {
    (1..=15).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b':' | b'-'))
        && !value.starts_with(|character: char| character.is_ascii_digit())
}

/// Physical Ethernet or Wi-Fi links. Bridges and container veths also carry
/// addresses but must never be offered as a LAN interface.
fn physical_interfaces_from(base: &Path) -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(entries) = std::fs::read_dir(base) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == "lo" || !valid_interface_name(&name) {
                continue;
            }
            if !entry.path().join("device").exists() {
                continue;
            }
            names.push(name);
        }
    }
    names.sort();
    names
}

fn physical_interfaces() -> Vec<String> {
    physical_interfaces_from(Path::new("/sys/class/net"))
}

fn network_default(interfaces: &[String]) -> NetworkConfig {
    NetworkConfig {
        interface: interfaces
            .first()
            .cloned()
            .unwrap_or_else(|| "eth0".to_owned()),
        mode: "dhcp".to_owned(),
        address: None,
        gateway: None,
        dns: Vec::new(),
    }
}

fn load_network(config: &Config, interfaces: &[String]) -> NetworkConfig {
    let fallback = network_default(interfaces);
    let Ok(bytes) = std::fs::read(network_state_path(config)) else {
        return fallback;
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return fallback;
    };
    let Ok(network) = parse_network_request(&value, interfaces) else {
        return fallback;
    };
    // A restored state file without the generated configuration would claim
    // a mode the device is not using.
    if network.mode == "static" && !persistent_network_path(config).is_file() {
        return fallback;
    }
    network
}

fn save_network(config: &Config, network: &NetworkConfig) -> io::Result<()> {
    let body = serde_json::to_vec(&network_json(network))?;
    atomic_write(&network_state_path(config), &body, 0o600)
}

fn parse_ipv4_cidr(value: &str) -> Option<(Ipv4Addr, u8)> {
    if value.len() > 64 {
        return None;
    }
    let (address, prefix) = value.split_once('/')?;
    let address: Ipv4Addr = address.parse().ok()?;
    let prefix: u8 = prefix.parse().ok()?;
    if prefix == 0
        || prefix > 32
        || address.is_loopback()
        || address.is_unspecified()
        || address.is_multicast()
        || address.is_broadcast()
        || address.is_link_local()
    {
        return None;
    }
    Some((address, prefix))
}

fn parse_gateway(value: &str) -> Option<Ipv4Addr> {
    let address: Ipv4Addr = value.parse().ok()?;
    (!address.is_loopback()
        && !address.is_unspecified()
        && !address.is_multicast()
        && !address.is_broadcast()
        && !address.is_link_local())
    .then_some(address)
}

fn same_subnet(address: Ipv4Addr, prefix: u8, gateway: Ipv4Addr) -> bool {
    if prefix >= 31 || address == gateway {
        return false;
    }
    let mask = u32::MAX << (32 - u32::from(prefix));
    (u32::from(address) & mask) == (u32::from(gateway) & mask)
}

fn parse_dns(value: &serde_json::Value) -> Result<Vec<String>, &'static str> {
    let Some(items) = value.as_array() else {
        return Err("invalid-dns");
    };
    if items.len() > MAX_DNS {
        return Err("invalid-dns");
    }
    let mut servers: Vec<String> = Vec::new();
    for item in items {
        let Some(text) = item.as_str() else {
            return Err("invalid-dns");
        };
        let address: IpAddr = text.trim().parse().map_err(|_| "invalid-dns")?;
        let usable = match address {
            IpAddr::V4(address) => !address.is_unspecified() && !address.is_multicast(),
            IpAddr::V6(address) => {
                !address.is_unspecified()
                    && !address.is_multicast()
                    && address
                        .segments()
                        .first()
                        .is_none_or(|segment| segment & 0xffc0 != 0xfe80)
            }
        };
        if !usable {
            return Err("invalid-dns");
        }
        let text = address.to_string();
        if !servers.contains(&text) {
            servers.push(text);
        }
    }
    Ok(servers)
}

fn parse_network_request(
    value: &serde_json::Value,
    interfaces: &[String],
) -> Result<NetworkConfig, &'static str> {
    let interface = value
        .get("interface")
        .and_then(|value| value.as_str())
        .ok_or("invalid-interface")?
        .trim()
        .to_owned();
    if !valid_interface_name(&interface) {
        return Err("invalid-interface");
    }
    if !interfaces.iter().any(|item| item == &interface) {
        return Err("unknown-interface");
    }
    let mode = value
        .get("mode")
        .and_then(|value| value.as_str())
        .ok_or("invalid-mode")?;
    if mode == "dhcp" {
        return Ok(NetworkConfig {
            interface,
            mode: "dhcp".to_owned(),
            address: None,
            gateway: None,
            dns: Vec::new(),
        });
    }
    if mode != "static" {
        return Err("invalid-mode");
    }
    let address = value
        .get("address")
        .and_then(|value| value.as_str())
        .ok_or("invalid-address")?
        .trim()
        .to_owned();
    let (ip, prefix) = parse_ipv4_cidr(&address).ok_or("invalid-address")?;
    let gateway = match value.get("gateway").and_then(|value| value.as_str()) {
        Some(raw) if !raw.trim().is_empty() => {
            let gateway = parse_gateway(raw.trim()).ok_or("invalid-gateway")?;
            if !same_subnet(ip, prefix, gateway) {
                return Err("gateway-outside-subnet");
            }
            Some(gateway.to_string())
        }
        _ => None,
    };
    let dns = match value.get("dns") {
        Some(value) => parse_dns(value)?,
        None => Vec::new(),
    };
    Ok(NetworkConfig {
        interface,
        mode: "static".to_owned(),
        address: Some(format!("{ip}/{prefix}")),
        gateway,
        dns,
    })
}

fn network_file_body(network: &NetworkConfig) -> String {
    let mut body = String::from(
        "# Generated by rumahl-host-config. Manual edits are replaced.\n[Match]\nName=",
    );
    body.push_str(&network.interface);
    body.push_str(
        "\n\n[Link]\nRequiredForOnline=carrier\n\n[Network]\nDHCP=no\nLinkLocalAddressing=ipv4\n",
    );
    if let Some(address) = network.address.as_deref() {
        body.push_str("Address=");
        body.push_str(address);
        body.push('\n');
    }
    if let Some(gateway) = network.gateway.as_deref() {
        body.push_str("Gateway=");
        body.push_str(gateway);
        body.push('\n');
    }
    for server in &network.dns {
        body.push_str("DNS=");
        body.push_str(server);
        body.push('\n');
    }
    body
}

fn write_network_file(config: &Config, network: &NetworkConfig) -> io::Result<()> {
    let body = network_file_body(network);
    let paths = [persistent_network_path(config), static_network_path(config)];
    if network.mode == "static" {
        for path in paths {
            atomic_write(&path, body.as_bytes(), 0o644)?;
        }
        return Ok(());
    }
    for path in paths {
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn run_networkctl(arguments: &[&str]) -> io::Result<()> {
    let status = Command::new("/usr/bin/networkctl")
        .args(arguments)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "networkctl {} exited with {status}",
            arguments.join(" ")
        )))
    }
}

fn apply_network(config: &Config, network: &NetworkConfig) -> io::Result<()> {
    let previous = [persistent_network_path(config), static_network_path(config)]
        .map(|path| std::fs::read(&path).ok());
    write_network_file(config, network)?;
    let applied = run_networkctl(&["reload"])
        .and_then(|()| run_networkctl(&["reconfigure", &network.interface]));
    if let Err(error) = applied {
        // Put the old file back so a rejected change never leaves the device
        // without the network it had before.
        for (path, bytes) in [persistent_network_path(config), static_network_path(config)]
            .into_iter()
            .zip(previous)
        {
            match bytes {
                Some(bytes) => {
                    let _ = atomic_write(&path, &bytes, 0o644);
                }
                None => {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
        let _ = run_networkctl(&["reload"]);
        let _ = run_networkctl(&["reconfigure", &network.interface]);
        return Err(error);
    }
    save_network(config, network)?;
    schedule_host_refresh(config.clone());
    Ok(())
}

/// A rejected Wi-Fi request. The code is a stable client-facing string; the
/// detail is logging-only and never echoes the passphrase.
#[derive(Debug)]
struct BrokerError {
    code: &'static str,
    detail: String,
}

impl BrokerError {
    fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }
}

/// Physical 802.11 links. iwd only manages these; Ethernet and container
/// interfaces must not be offered as Wi-Fi targets.
fn wireless_interfaces_from(base: &Path) -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(entries) = std::fs::read_dir(base) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == "lo" || !valid_interface_name(&name) {
                continue;
            }
            let path = entry.path();
            if path.join("wireless").exists() || path.join("phy80211").exists() {
                names.push(name);
            }
        }
    }
    names.sort();
    names
}

fn wireless_interfaces() -> Vec<String> {
    wireless_interfaces_from(Path::new("/sys/class/net"))
}

/// Runs iwctl without a shell and kills it when iwd or D-Bus does not answer.
/// The broker handles one request at a time, so a stuck scan must not block
/// app port allocation forever.
fn run_iwctl(arguments: &[&str], timeout: Duration) -> io::Result<String> {
    let mut child = Command::new(IWCTL)
        .args(arguments)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait()? {
            Some(status) => {
                let mut output = String::new();
                if let Some(mut stdout) = child.stdout.take() {
                    let _ = stdout.read_to_string(&mut output);
                }
                if status.success() {
                    return Ok(output);
                }
                return Err(io::Error::other(format!(
                    "iwctl {} exited with {status}",
                    arguments.join(" ")
                )));
            }
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::Error::other("iwctl timed out"));
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn split_last_token(value: &str) -> Option<(&str, &str)> {
    let trimmed = value.trim_end();
    let index = trimmed.rfind(char::is_whitespace)?;
    let token = trimmed[index..].trim();
    let rest = trimmed[..index].trim_end();
    if token.is_empty() || rest.is_empty() {
        return None;
    }
    Some((rest, token))
}

/// A valid iwd profile file name is the escaped SSID. Only printable ASCII
/// without path, escape or separator characters is accepted, so the file name
/// needs no escaping and can never leave `/var/lib/iwd`.
fn valid_ssid(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_SSID
        && !value.starts_with('.')
        && value
            .bytes()
            .all(|byte| (0x20..=0x7e).contains(&byte) && !matches!(byte, b'/' | b'\\' | b'='))
}

/// WPA-PSK passphrases are 8 to 63 printable ASCII characters. The empty
/// string selects an open network and is handled separately.
fn valid_passphrase(value: &str) -> bool {
    value.is_empty()
        || (8..=MAX_PASSPHRASE).contains(&value.len())
            && value.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
}

fn wifi_profile_name(ssid: &str, secure: bool) -> String {
    format!("{ssid}.{}", if secure { "psk" } else { "open" })
}

fn wifi_profile_body(passphrase: &str) -> String {
    if passphrase.is_empty() {
        "[Settings]\nAutoConnect=true\n".to_owned()
    } else {
        format!("[Security]\nPassphrase={passphrase}\n")
    }
}

fn write_wifi_profile(config: &Config, ssid: &str, passphrase: &str) -> io::Result<PathBuf> {
    std::fs::create_dir_all(&config.iwd_dir)?;
    // An older profile for the same SSID with a different security type would
    // make iwd pick the wrong one, so keep exactly one.
    for other in [
        config.iwd_dir.join(wifi_profile_name(ssid, true)),
        config.iwd_dir.join(wifi_profile_name(ssid, false)),
    ] {
        let _ = std::fs::remove_file(other);
    }
    let path = config
        .iwd_dir
        .join(wifi_profile_name(ssid, !passphrase.is_empty()));
    atomic_write(&path, wifi_profile_body(passphrase).as_bytes(), 0o600)?;
    Ok(path)
}

fn wifi_interface_arg(value: &serde_json::Value) -> Option<String> {
    let interface = value
        .get("interface")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| valid_interface_name(value) && *value != "lo")?;
    Some(interface.to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WifiNetwork {
    ssid: String,
    security: String,
    signal: u8,
    connected: bool,
}

fn signal_percent(token: &str) -> Option<u8> {
    if !token.is_empty() && token.len() <= 5 && token.bytes().all(|byte| byte == b'*') {
        return Some(((token.len() * 100 / 5) as u8).max(5));
    }
    // Newer iwd versions can print RSSI in dBm.
    token
        .parse::<i32>()
        .ok()
        .filter(|value| (-100..=0).contains(value))
        .map(|value| ((value + 100) as u8).max(1))
}

fn parse_wifi_network(line: &str) -> Option<WifiNetwork> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return None;
    }
    let (connected, body) = match trimmed.strip_prefix('>') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, trimmed),
    };
    let (rest, signal) = split_last_token(body)?;
    let signal = signal_percent(signal)?;
    let (ssid, security) = split_last_token(rest)?;
    let security = security.to_ascii_lowercase();
    if !matches!(
        security.as_str(),
        "open" | "wep" | "psk" | "sae" | "8021x" | "owe"
    ) {
        return None;
    }
    if !valid_ssid(ssid) {
        return None;
    }
    Some(WifiNetwork {
        ssid: ssid.to_owned(),
        security,
        signal,
        connected,
    })
}

fn parse_station_show(output: &str) -> (String, Option<String>) {
    let mut state = "unknown".to_owned();
    let mut connected = None;
    for line in output.lines() {
        let Some((key, value)) = line.trim().split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "State" if !value.is_empty() => state = value.to_owned(),
            "Connected network" if !value.is_empty() => connected = Some(value.to_owned()),
            _ => {}
        }
    }
    (state, connected)
}

fn wifi_station_state(interface: &str) -> (String, Option<String>) {
    match run_iwctl(&["station", interface, "show"], Duration::from_secs(10)) {
        Ok(output) => parse_station_show(&output),
        Err(_) => ("unknown".to_owned(), None),
    }
}

fn wifi_networks(interface: &str, connected: Option<&str>) -> Vec<WifiNetwork> {
    let Ok(output) = run_iwctl(
        &["station", interface, "get-networks"],
        Duration::from_secs(10),
    ) else {
        return Vec::new();
    };
    let mut networks: Vec<WifiNetwork> = Vec::new();
    for line in output.lines() {
        let Some(mut network) = parse_wifi_network(line) else {
            continue;
        };
        if connected.is_some_and(|ssid| ssid == network.ssid) {
            network.connected = true;
        }
        match networks.iter_mut().find(|item| item.ssid == network.ssid) {
            Some(existing) if network.signal > existing.signal => *existing = network,
            Some(_) => {}
            None => networks.push(network),
        }
    }
    if let Some(ssid) = connected
        && !networks.iter().any(|network| network.ssid == ssid)
    {
        networks.push(WifiNetwork {
            ssid: ssid.to_owned(),
            security: "unknown".to_owned(),
            signal: 100,
            connected: true,
        });
    }
    networks.sort_by(|left, right| {
        right
            .connected
            .cmp(&left.connected)
            .then(right.signal.cmp(&left.signal))
            .then(left.ssid.cmp(&right.ssid))
    });
    networks
}

fn wifi_state(request: &serde_json::Value) -> serde_json::Value {
    let interfaces = wireless_interfaces();
    if interfaces.is_empty() {
        return serde_json::json!({
            "ok": true,
            "available": false,
            "interfaces": [],
            "interface": null,
            "state": "unavailable",
            "connected": null,
            "networks": [],
        });
    }
    let interface = wifi_interface_arg(request)
        .filter(|requested| interfaces.contains(requested))
        .unwrap_or_else(|| interfaces[0].clone());
    let (state, connected) = wifi_station_state(&interface);
    let networks = wifi_networks(&interface, connected.as_deref());
    let networks: Vec<serde_json::Value> = networks
        .iter()
        .map(|network| {
            serde_json::json!({
                "ssid": network.ssid,
                "security": network.security,
                "signal": network.signal,
                "connected": network.connected,
            })
        })
        .collect();
    serde_json::json!({
        "ok": true,
        "available": true,
        "interfaces": interfaces,
        "interface": interface,
        "state": state,
        "connected": connected,
        "networks": networks,
    })
}

fn scan_wifi(interface: Option<&str>) -> Result<(), BrokerError> {
    let interfaces = wireless_interfaces();
    if interfaces.is_empty() {
        return Err(BrokerError::new(
            "wifi-unavailable",
            "no wireless interface",
        ));
    }
    let interface = interface
        .filter(|requested| interfaces.iter().any(|item| item == requested))
        .unwrap_or(interfaces[0].as_str());
    match run_iwctl(&["station", interface, "scan"], Duration::from_secs(20)) {
        Ok(_) => Ok(()),
        Err(error) if error.to_string().contains("in progress") => Ok(()),
        Err(error) => Err(BrokerError::new("wifi-scan-failed", error.to_string())),
    }
}

fn connect_wifi(config: &Config, value: &serde_json::Value) -> Result<(), BrokerError> {
    let interfaces = wireless_interfaces();
    if interfaces.is_empty() {
        return Err(BrokerError::new(
            "wifi-unavailable",
            "no wireless interface",
        ));
    }
    let interface = wifi_interface_arg(value)
        .filter(|requested| interfaces.contains(requested))
        .unwrap_or_else(|| interfaces[0].clone());
    let ssid = value
        .get("ssid")
        .and_then(|value| value.as_str())
        .ok_or_else(|| BrokerError::new("invalid-ssid", "missing ssid"))?;
    if !valid_ssid(ssid) {
        return Err(BrokerError::new("invalid-ssid", "ssid rejected"));
    }
    let passphrase = value
        .get("passphrase")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    if !valid_passphrase(passphrase) {
        return Err(BrokerError::new(
            "invalid-passphrase",
            "passphrase rejected",
        ));
    }
    let path = write_wifi_profile(config, ssid, passphrase)
        .map_err(|error| BrokerError::new("wifi-profile-failed", error.to_string()))?;
    if let Err(error) = run_iwctl(
        &["station", &interface, "connect", ssid],
        Duration::from_secs(30),
    ) {
        let _ = std::fs::remove_file(&path);
        return Err(BrokerError::new("wifi-connect-failed", error.to_string()));
    }
    for _ in 0..40 {
        let (state, _) = wifi_station_state(&interface);
        if state == "connected" {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    // Keep a wrong passphrase out of the autoconnect loop.
    let _ = std::fs::remove_file(&path);
    Err(BrokerError::new(
        "wifi-timeout",
        "station did not reach connected state",
    ))
}

fn disconnect_wifi(value: &serde_json::Value) -> Result<(), BrokerError> {
    let interfaces = wireless_interfaces();
    if interfaces.is_empty() {
        return Err(BrokerError::new(
            "wifi-unavailable",
            "no wireless interface",
        ));
    }
    let interface = wifi_interface_arg(value)
        .filter(|requested| interfaces.contains(requested))
        .unwrap_or_else(|| interfaces[0].clone());
    run_iwctl(
        &["station", &interface, "disconnect"],
        Duration::from_secs(10),
    )
    .map(|_| ())
    .map_err(|error| BrokerError::new("wifi-disconnect-failed", error.to_string()))
}

/// Runs a root helper with a hard timeout and captures stdout. The broker is
/// single-threaded, so a helper that never returns must not wedge it.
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
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait()? {
            Some(status) => {
                let mut output = Vec::new();
                if let Some(mut stdout) = child.stdout.take() {
                    let _ = stdout.read_to_end(&mut output);
                }
                if status.success() {
                    return Ok(output);
                }
                return Err(io::Error::other(format!(
                    "helper {} exited with {status}",
                    arguments.join(" ")
                )));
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

/// Whole disks that can hold an installation. Partitions, loop, ram, dm and
/// md devices are never offered; the disk hosting the running root is hidden.
fn installer_disks() -> Vec<serde_json::Value> {
    let running = running_disk_name();
    let mut disks = Vec::new();
    let Ok(entries) = std::fs::read_dir("/sys/class/block") else {
        return disks;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.bytes().all(|byte| byte.is_ascii_alphanumeric())
            || name.starts_with("loop")
            || name.starts_with("ram")
            || name.starts_with("dm-")
            || name.starts_with("md")
            || name.starts_with("sr")
        {
            continue;
        }
        let path = entry.path();
        if !path.join("device").exists() || path.join("partition").exists() {
            continue;
        }
        if running.as_deref() == Some(name.as_str()) {
            continue;
        }
        let Ok(sectors) = std::fs::read_to_string(path.join("size"))
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .ok_or(())
        else {
            continue;
        };
        let bytes = sectors * 512;
        if bytes < 8 * 1024 * 1024 * 1024 {
            continue;
        }
        let removable = std::fs::read_to_string(path.join("removable"))
            .map(|value| value.trim() == "1")
            .unwrap_or(false);
        let model = std::fs::read_to_string(path.join("device/model"))
            .map(|value| value.trim().to_owned())
            .unwrap_or_default();
        disks.push(serde_json::json!({
            "name": name,
            "path": format!("/dev/{name}"),
            "bytes": bytes,
            "removable": removable,
            "model": model,
        }));
    }
    disks.sort_by(|left, right| {
        left["name"]
            .as_str()
            .unwrap_or("")
            .cmp(right["name"].as_str().unwrap_or(""))
    });
    disks
}

fn running_disk_name() -> Option<String> {
    let cmdline = std::fs::read_to_string("/proc/cmdline").ok()?;
    let uuid = cmdline
        .split_whitespace()
        .find_map(|field| field.strip_prefix("root=PARTUUID="))?;
    let link = std::fs::canonicalize(format!("/dev/disk/by-partuuid/{uuid}")).ok()?;
    let name = link.file_name()?.to_str()?;
    let sys = std::fs::canonicalize(format!("/sys/class/block/{name}")).ok()?;
    Some(sys.parent()?.file_name()?.to_str()?.to_owned())
}

fn installer_status(config: &Config) -> serde_json::Value {
    let available = config.installer.is_file();
    let job = std::fs::read(config.installer_status_dir.join("status.json"))
        .ok()
        .filter(|bytes| bytes.len() <= 4096)
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    serde_json::json!({
        "ok": true,
        "available": available,
        "disks": if available { installer_disks() } else { Vec::new() },
        "job": job,
    })
}

fn installer_start(
    config: &Config,
    value: &serde_json::Value,
) -> Result<serde_json::Value, BrokerError> {
    if !config.installer.is_file() {
        return Err(BrokerError::new(
            "unsupported",
            "installer is not shipped in this image",
        ));
    }
    let name = value
        .get("disk")
        .and_then(|value| value.as_str())
        .ok_or_else(|| BrokerError::new("invalid-disk", "missing disk"))?;
    if name.is_empty() || name.len() > 32 || !name.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return Err(BrokerError::new("invalid-disk", "unexpected disk name"));
    }
    // Re-derive the allowlist instead of trusting the caller.
    let allowed = installer_disks()
        .iter()
        .any(|disk| disk["name"].as_str() == Some(name));
    if !allowed {
        return Err(BrokerError::new("invalid-disk", "disk is not installable"));
    }
    if config.installer_status_dir.exists() {
        let _ = std::fs::remove_file(config.installer_status_dir.join("status.json"));
    }
    let device = format!("/dev/{name}");
    let _ = Command::new("/usr/bin/systemd-run")
        .args([
            "--unit=rumahl-install",
            "--collect",
            "--quiet",
            "--no-block",
            "--setenv=PATH=/usr/sbin:/usr/bin:/sbin:/bin",
            &config.installer.to_string_lossy(),
            &device,
        ])
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| BrokerError::new("installer-failed", error.to_string()))?;
    Ok(serde_json::json!({ "ok": true, "disk": name }))
}

/// Verifies the official catalog signature against the catalog keys authorized
/// by the root-signed trust metadata, with a built-in bootstrap key.
fn store_catalog_verify(config: &Config, value: &serde_json::Value) -> serde_json::Value {
    let document = value
        .get("document")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let signature = value
        .get("signature")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    if document.is_empty()
        || signature.is_empty()
        || document.len() > 2 * 1024 * 1024
        || signature.len() > 16 * 1024
    {
        return serde_json::json!({ "ok": false, "error": "invalid-request" });
    }
    let state_path = config.store_trust_dir.join("state.json");
    let catalog_state_path = config.store_trust_dir.join("catalog-state.json");
    let keys = match std::fs::read(&state_path)
        .ok()
        .and_then(|bytes| rumahl_app_packages::store_trust::catalog_keys(&bytes).ok())
        .filter(|keys| !keys.is_empty())
    {
        Some(keys) => keys,
        None => match std::fs::read(&config.store_catalog_keys)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<CatalogKeysFile>(&bytes).ok())
        {
            Some(file) => file.catalog_keys,
            None => {
                return serde_json::json!({ "ok": false, "error": "untrusted", "detail": "no catalog keys" });
            }
        },
    };
    let stored = std::fs::read(&catalog_state_path).ok();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    match rumahl_app_packages::store_trust::verify_catalog(
        document.as_bytes(),
        signature.as_bytes(),
        &keys,
        stored.as_deref(),
        now,
    ) {
        Ok(verified) => {
            let state = match rumahl_app_packages::store_trust::catalog_state(&verified, now) {
                Ok(state) => state,
                Err(error) => {
                    return serde_json::json!({ "ok": false, "error": "invalid", "detail": error.to_string() });
                }
            };
            match atomic_write(&catalog_state_path, &state, 0o644) {
                Ok(()) => serde_json::json!({
                    "ok": true,
                    "version": verified.version,
                    "expires": verified.expires,
                }),
                Err(error) => {
                    serde_json::json!({ "ok": false, "error": "io", "detail": error.to_string() })
                }
            }
        }
        Err(error) => {
            let code = match &error {
                rumahl_app_packages::store_trust::StoreTrustError::Rollback { .. } => "rollback",
                rumahl_app_packages::store_trust::StoreTrustError::VersionReuse => "version-reuse",
                rumahl_app_packages::store_trust::StoreTrustError::Expired => "expired",
                _ => "invalid",
            };
            serde_json::json!({ "ok": false, "error": code, "detail": error.to_string() })
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogKeysFile {
    #[serde(default)]
    catalog_keys: Vec<rumahl_app_packages::store_trust::CatalogKey>,
}

/// Verifies the root-signed store metadata and replaces the runtime trust
/// store. The platform only supplies bytes; the trust decision stays with root.
fn store_trust_install(config: &Config, value: &serde_json::Value) -> serde_json::Value {
    let document = value
        .get("document")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let signature = value
        .get("signature")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    if document.is_empty()
        || signature.is_empty()
        || document.len() > 256 * 1024
        || signature.len() > 16 * 1024
    {
        return serde_json::json!({ "ok": false, "error": "invalid-request" });
    }
    let Ok(roots) = std::fs::read(&config.store_root_keys) else {
        return serde_json::json!({ "ok": false, "error": "untrusted", "detail": "root keys are missing" });
    };
    let built_in = std::fs::read(&config.package_trust_store).unwrap_or_default();
    let state_path = config.store_trust_dir.join("state.json");
    let stored = match std::fs::read(&state_path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return serde_json::json!({ "ok": false, "error": "io", "detail": error.to_string() });
        }
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    match rumahl_app_packages::store_trust::install(
        document.as_bytes(),
        signature.as_bytes(),
        &roots,
        &built_in,
        stored.as_deref(),
        now,
    ) {
        Ok(installed) => {
            let store_path = config.store_trust_dir.join("package-trust-store.json");
            let result = atomic_write(&store_path, &installed.store, 0o644)
                .and_then(|()| atomic_write(&state_path, &installed.state, 0o644));
            match result {
                Ok(()) => serde_json::json!({
                    "ok": true,
                    "version": installed.version,
                    "expires": installed.expires,
                    "publisherKeys": installed.publisher_keys,
                    "catalogKeys": installed.catalog_keys,
                }),
                Err(error) => {
                    serde_json::json!({ "ok": false, "error": "io", "detail": error.to_string() })
                }
            }
        }
        Err(error) => {
            let code = match &error {
                rumahl_app_packages::store_trust::StoreTrustError::Rollback { .. } => "rollback",
                rumahl_app_packages::store_trust::StoreTrustError::VersionReuse => "version-reuse",
                rumahl_app_packages::store_trust::StoreTrustError::Expired => "expired",
                rumahl_app_packages::store_trust::StoreTrustError::Untrusted(_) => "untrusted",
                _ => "invalid",
            };
            serde_json::json!({ "ok": false, "error": code, "detail": error.to_string() })
        }
    }
}

fn system_update_status(config: &Config) -> serde_json::Value {
    if !config.system_update.is_file() {
        return serde_json::json!({ "ok": false, "error": "unsupported" });
    }
    match run_helper_capture(&config.system_update, &["status"], Duration::from_secs(10)) {
        Ok(output) => match serde_json::from_slice::<serde_json::Value>(&output) {
            Ok(mut value) => {
                if let Some(object) = value.as_object_mut() {
                    object.insert("ok".to_owned(), serde_json::Value::Bool(true));
                }
                value
            }
            Err(error) => serde_json::json!({
                "ok": false,
                "error": "invalid-status",
                "detail": error.to_string(),
            }),
        },
        Err(error) => serde_json::json!({
            "ok": false,
            "error": "unsupported",
            "detail": error.to_string(),
        }),
    }
}

/// The artifact path comes from the platform. Only a plain `.tar.zst` inside
/// the platform's download directory is accepted; the helper never receives a
/// caller-supplied command.
fn system_update_apply(
    config: &Config,
    value: &serde_json::Value,
) -> Result<serde_json::Value, BrokerError> {
    if !config.system_update.is_file() {
        return Err(BrokerError::new(
            "unsupported",
            "system-update helper is not installed",
        ));
    }
    let artifact = value
        .get("artifact")
        .and_then(|value| value.as_str())
        .ok_or_else(|| BrokerError::new("invalid-artifact", "missing artifact"))?;
    let path = Path::new(artifact);
    if !path.is_absolute() || !artifact.ends_with(".tar.zst") {
        return Err(BrokerError::new("invalid-artifact", "unexpected artifact"));
    }
    let canonical = std::fs::canonicalize(path)
        .map_err(|error| BrokerError::new("invalid-artifact", error.to_string()))?;
    let base = std::fs::canonicalize(&config.update_dir)
        .map_err(|error| BrokerError::new("invalid-artifact", error.to_string()))?;
    if !canonical.starts_with(&base) || canonical == base {
        return Err(BrokerError::new(
            "invalid-artifact",
            "artifact is outside the download directory",
        ));
    }
    let metadata = std::fs::metadata(&canonical)
        .map_err(|error| BrokerError::new("invalid-artifact", error.to_string()))?;
    if !metadata.is_file() || metadata.len() > 4 * 1024 * 1024 * 1024 {
        return Err(BrokerError::new("invalid-artifact", "artifact rejected"));
    }
    let result = run_helper_capture(
        &config.system_update,
        &["apply", &canonical.to_string_lossy()],
        Duration::from_secs(900),
    )
    .map_err(|error| BrokerError::new("apply-failed", error.to_string()))?;
    let text = String::from_utf8_lossy(&result);
    Ok(text
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .unwrap_or_else(|| serde_json::json!({ "ok": true })))
}

/// Re-publish the addresses, certificate SANs and nginx host allowlist after
/// networkd applies a change. Detached so the request returns before the
/// connection possibly moves to a different address.
fn schedule_host_refresh(config: Config) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        let _ = Command::new("/usr/bin/systemctl")
            .args(["restart", "rumahl-hosts.service"])
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if let Err(error) = refresh_tls(&config) {
            eprintln!("host config: TLS refresh after network change failed: {error}");
        }
        let _ = reload_nginx(&config);
    });
}

fn load_state(config: &Config) -> io::Result<State> {
    let path = config.state_dir.join("app-ports.json");
    let Ok(bytes) = std::fs::read(path) else {
        return Ok(State::default());
    };
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let mut state = State::default();
    if let Some(routes) = value.get("routes").and_then(|value| value.as_object()) {
        for (installation, route) in routes {
            if !valid_installation(installation) {
                continue;
            }
            let Some(public) = route
                .get("public")
                .and_then(|value| value.as_u64())
                .and_then(|value| u16::try_from(value).ok())
                .filter(|port| *port > 1023)
            else {
                continue;
            };
            let upstream = route.get("upstream").and_then(|value| {
                let host = value.get("host")?.as_str()?;
                let address = host.parse::<Ipv4Addr>().ok()?;
                let port = value
                    .get("port")
                    .and_then(|value| value.as_u64())
                    .and_then(|value| u16::try_from(value).ok())
                    .filter(|port| *port > 1023 && *port != public)?;
                if address.is_loopback() || !docker_private(address) {
                    return None;
                }
                Some(Upstream {
                    host: host.to_owned(),
                    port,
                })
            });
            state
                .routes
                .insert(installation.clone(), AppRoute { public, upstream });
        }
    } else if let Some(ports) = value.get("ports").and_then(|value| value.as_object()) {
        // State written before container app hosts existed.
        for (installation, port) in ports {
            if !valid_installation(installation) {
                continue;
            }
            if let Some(public) = port
                .as_u64()
                .and_then(|port| u16::try_from(port).ok())
                .filter(|port| *port > 1023)
            {
                state.routes.insert(
                    installation.clone(),
                    AppRoute {
                        public,
                        upstream: None,
                    },
                );
            }
        }
    }
    Ok(state)
}

fn save_state(config: &Config, state: &State) -> io::Result<()> {
    let routes: BTreeMap<&String, serde_json::Value> = state
        .routes
        .iter()
        .map(|(installation, route)| {
            let mut value = serde_json::json!({ "public": route.public });
            if let Some(upstream) = route.upstream.as_ref() {
                value["upstream"] = serde_json::json!({
                    "host": upstream.host,
                    "port": upstream.port,
                });
            }
            (installation, value)
        })
        .collect();
    let body = serde_json::to_vec(&serde_json::json!({ "routes": routes }))?;
    atomic_write(&config.state_dir.join("app-ports.json"), &body, 0o600)
}

/// Read-only copy for the unprivileged platform service.
fn write_ports_file(config: &Config, state: &State) -> io::Result<()> {
    let body = serde_json::to_vec(&serde_json::json!({
        "ports": public_ports(state),
        "upstreams": upstream_ports(state),
    }))?;
    atomic_write(&config.ports_file, &body, 0o644)
}

/// The app host ports are the only dynamic part of the firewall. One nft
/// transaction replaces the set, so the policy is never partially applied.
fn nft_script(state: &State) -> String {
    let mut ports: Vec<u16> = state.routes.values().map(|route| route.public).collect();
    ports.sort_unstable();
    ports.dedup();
    let mut script = String::from("flush set inet rumahl app_ports\n");
    if !ports.is_empty() {
        let list = ports
            .iter()
            .map(u16::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        script.push_str(&format!("add element inet rumahl app_ports {{ {list} }}\n"));
    }
    script
}

/// One container reach as reported by Docker: the network name and the
/// outbound mode written by the runtime supervisor.
struct AppEgress {
    mode: String,
    network: String,
}

/// Collects the reach of every managed container. Stopped containers are
/// included so their rules exist before the container is started.
fn app_egress(config: &Config) -> io::Result<Vec<AppEgress>> {
    let output = docker_output(
        config,
        [
            "ps",
            "-a",
            "--filter",
            "label=com.rumahl.managed=true",
            "--format",
            "{{.Label \"com.rumahl.network.mode\"}}|{{.Label \"com.rumahl.network\"}}",
        ],
    )?;
    let mut egress = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((mode, network)) = line.split_once('|') else {
            return Err(io::Error::other("unexpected docker ps output"));
        };
        // Containers created before scoped permissions existed have no label
        // and keep the historical broad reach.
        let mode = if mode.is_empty() { "full" } else { mode };
        match mode {
            "none" | "full" | "internet" | "local" => {}
            _ => return Err(io::Error::other("unknown app network mode")),
        }
        if network.is_empty() && mode != "none" {
            return Err(io::Error::other("app container has no network"));
        }
        egress.push(AppEgress {
            mode: mode.to_owned(),
            network: network.to_owned(),
        });
    }
    Ok(egress)
}

fn docker_output<I, S>(config: &Config, arguments: I) -> io::Result<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let output = Command::new(&config.docker)
        .args(arguments)
        .env_clear()
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "docker exited with {}",
            output.status
        )));
    }
    if output.stdout.len() > 64 * 1024 {
        return Err(io::Error::other("docker output too large"));
    }
    String::from_utf8(output.stdout).map_err(|_| io::Error::other("docker output is not UTF-8"))
}

/// IPv4 subnets of one managed app network. IPv6 is skipped: the app bridges
/// are IPv4-only unless an administrator enabled Docker IPv6.
fn network_subnets(config: &Config, network: &str) -> io::Result<Vec<String>> {
    if network.is_empty() || network.len() > 63 {
        return Err(io::Error::other("invalid app network"));
    }
    let format = "{{range .IPAM.Config}}{{.Subnet}} {{end}}";
    let output = docker_output(config, ["network", "inspect", "--format", format, network])?;
    let mut subnets = Vec::new();
    for value in output.split_whitespace() {
        let Some((address, prefix)) = value.split_once('/') else {
            continue;
        };
        let Ok(address) = address.parse::<Ipv4Addr>() else {
            // Docker reports IPv6 subnets here as well; they are not enforced.
            continue;
        };
        let prefix = prefix
            .parse::<u8>()
            .map_err(|_| io::Error::other("invalid docker subnet"))?;
        if prefix > 32 {
            return Err(io::Error::other("invalid docker subnet"));
        }
        subnets.push(format!("{address}/{prefix}"));
    }
    if subnets.is_empty() {
        return Err(io::Error::other("app network has no IPv4 subnet"));
    }
    Ok(subnets)
}

/// Builds the nft transaction for scoped app reach. `internet` apps may not
/// reach private, link-local or multicast destinations; `local` apps may not
/// reach public ones. Both sets are replaced atomically.
fn egress_script(internet: &[String], local: &[String]) -> String {
    let mut script = String::from("flush set inet rumahl egress_internet\n");
    script.push_str("flush set inet rumahl egress_local\n");
    for (set, subnets) in [("egress_internet", internet), ("egress_local", local)] {
        if subnets.is_empty() {
            continue;
        }
        let list = subnets.join(", ");
        script.push_str(&format!("add element inet rumahl {set} {{ {list} }}\n"));
    }
    script
}

/// Reconciles the host firewall with the reach of every managed container.
fn sync_egress(config: &Config) -> io::Result<()> {
    let egress = app_egress(config)?;
    let mut internet = Vec::new();
    let mut local = Vec::new();
    for app in &egress {
        let target = match app.mode.as_str() {
            "internet" => &mut internet,
            "local" => &mut local,
            _ => continue,
        };
        for subnet in network_subnets(config, &app.network)? {
            if !target.contains(&subnet) {
                target.push(subnet);
            }
        }
    }
    internet.sort_unstable();
    local.sort_unstable();
    let script = egress_script(&internet, &local);
    let path = config.state_dir.join("app-egress.nft");
    atomic_write(&path, script.as_bytes(), 0o600)?;
    let status = Command::new(&config.nft)
        .arg("-f")
        .arg(&path)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("nft exited with {status}")))
    }
}

/// Publish the route table and the matching firewall set.
///
/// A missing or unloaded nftables table must not fail port allocation: apps
/// keep working on an image without the firewall, and the boot unit loads the
/// policy again. The error is logged instead.
fn publish_ports(config: &Config, state: &State) -> io::Result<()> {
    write_ports_file(config, state)?;
    if let Err(error) = sync_firewall(config, state) {
        eprintln!("host config: firewall set not updated: {error}");
    }
    Ok(())
}

fn sync_firewall(config: &Config, state: &State) -> io::Result<()> {
    let script = nft_script(state);
    let path = config.state_dir.join("app-ports.nft");
    atomic_write(&path, script.as_bytes(), 0o600)?;
    let status = Command::new(&config.nft)
        .arg("-f")
        .arg(&path)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("nft exited with {status}")))
    }
}

/// Fixed paths the unprivileged platform cannot size itself. The broker runs
/// as root and returns bytes only, never file names.
fn storage_usage() -> Vec<serde_json::Value> {
    const PATHS: &[(&str, &str)] = &[
        ("images", "/var/lib/rumahl-runtime-images"),
        ("state", "/var/lib/rumahl"),
        ("updates", "/var/lib/rumahl/system-updates"),
    ];
    let du = if Path::new("/usr/bin/du").is_file() {
        "/usr/bin/du"
    } else {
        "/bin/du"
    };
    PATHS
        .iter()
        .filter_map(|(id, path)| {
            let output = Command::new(du)
                .args(["-sk", path])
                .env_clear()
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .ok()?;
            if !output.status.success() {
                return None;
            }
            let text = String::from_utf8(output.stdout).ok()?;
            let kb: u64 = text.split_whitespace().next()?.parse().ok()?;
            Some(serde_json::json!({ "id": id, "bytes": kb * 1024 }))
        })
        .collect()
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
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !status.success() {
        return Err(format!("{program} exited with {status}").into());
    }
    Ok(())
}

fn reload_nginx(_config: &Config) -> io::Result<()> {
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
    let mut network_dir = None;
    let mut iwd_dir = None;
    let mut nft = None;
    let mut docker = None;
    let mut system_update = None;
    let mut update_dir = None;
    let mut installer = None;
    let mut installer_status_dir = None;
    let mut store_root_keys = None;
    let mut store_trust_dir = None;
    let mut package_trust_store = None;
    let mut store_catalog_keys = None;
    let mut platform_user = None;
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
            "--network-dir" => network_dir = Some(PathBuf::from(value)),
            "--iwd-dir" => iwd_dir = Some(PathBuf::from(value)),
            "--nft" => nft = Some(PathBuf::from(value)),
            "--docker" => docker = Some(PathBuf::from(value)),
            "--system-update" => system_update = Some(PathBuf::from(value)),
            "--update-dir" => update_dir = Some(PathBuf::from(value)),
            "--installer" => installer = Some(PathBuf::from(value)),
            "--installer-status-dir" => installer_status_dir = Some(PathBuf::from(value)),
            "--store-root-keys" => store_root_keys = Some(PathBuf::from(value)),
            "--store-trust-dir" => store_trust_dir = Some(PathBuf::from(value)),
            "--package-trust-store" => package_trust_store = Some(PathBuf::from(value)),
            "--store-catalog-keys" => store_catalog_keys = Some(PathBuf::from(value)),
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

    Ok(Config {
        socket,
        state_dir: state_dir.ok_or("missing --state-dir")?,
        app_conf_dir: app_conf_dir.ok_or("missing --app-conf-dir")?,
        ports_file: ports_file.ok_or("missing --ports-file")?,
        tls_dir: tls_dir.ok_or("missing --tls-dir")?,
        ca_dir: ca_dir.ok_or("missing --ca-dir")?,
        hosts_file: hosts_file.ok_or("missing --hosts-file")?,
        ips_file: ips_file.ok_or("missing --ips-file")?,
        network_dir: network_dir.ok_or("missing --network-dir")?,
        iwd_dir: iwd_dir.ok_or("missing --iwd-dir")?,
        nft: nft.ok_or("missing --nft")?,
        docker: docker.ok_or("missing --docker")?,
        system_update: system_update.ok_or("missing --system-update")?,
        update_dir: update_dir.ok_or("missing --update-dir")?,
        installer: installer.ok_or("missing --installer")?,
        installer_status_dir: installer_status_dir.ok_or("missing --installer-status-dir")?,
        store_root_keys: store_root_keys.ok_or("missing --store-root-keys")?,
        store_trust_dir: store_trust_dir.ok_or("missing --store-trust-dir")?,
        package_trust_store: package_trust_store.ok_or("missing --package-trust-store")?,
        store_catalog_keys: store_catalog_keys.ok_or("missing --store-catalog-keys")?,
        platform_uid,
        socket_gid,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(root: &Path) -> Config {
        Config {
            socket: root.join("control.sock"),
            state_dir: root.join("state"),
            app_conf_dir: root.join("apps"),
            ports_file: root.join("ports.json"),
            tls_dir: root.join("tls"),
            ca_dir: root.join("ca"),
            hosts_file: root.join("hosts"),
            ips_file: root.join("ips"),
            network_dir: root.join("network"),
            iwd_dir: root.join("iwd"),
            nft: root.join("nft"),
            docker: root.join("docker"),
            system_update: root.join("system-update"),
            update_dir: root.join("updates"),
            installer: root.join("installer"),
            installer_status_dir: root.join("installer-status"),
            store_root_keys: root.join("store-root-keys.json"),
            store_trust_dir: root.join("store-trust"),
            package_trust_store: root.join("package-trust-store.json"),
            store_catalog_keys: root.join("store-catalog-keys.json"),
            platform_uid: 0,
            socket_gid: None,
        }
    }

    fn installation() -> &'static str {
        "01990000-0000-7000-8000-000000000001"
    }

    #[test]
    fn iwd_network_table_is_parsed_with_spaces_in_the_ssid() {
        let connected = parse_wifi_network(">            My Home Wifi      psk  ****").unwrap();
        assert_eq!(connected.ssid, "My Home Wifi");
        assert_eq!(connected.security, "psk");
        assert_eq!(connected.signal, 80);
        assert!(connected.connected);

        let guest =
            parse_wifi_network("                                    Guest Net      sae   *****")
                .unwrap();
        assert_eq!(guest.ssid, "Guest Net");
        assert_eq!(guest.signal, 100);
        assert!(!guest.connected);

        // Non-ASCII and header rows are rejected instead of guessed.
        assert!(parse_wifi_network("   Caf\u{e9}   open   **").is_none());
        assert!(parse_wifi_network("Network name   Security   Signal").is_none());
    }

    #[test]
    fn wifi_validation_rejects_paths_and_short_passphrases() {
        assert!(valid_ssid("Home Wifi"));
        assert!(!valid_ssid(""));
        assert!(!valid_ssid(".hidden"));
        assert!(!valid_ssid("a/b"));
        assert!(!valid_ssid("a\\b"));
        assert!(!valid_ssid("a=b"));
        assert!(!valid_ssid(&"x".repeat(33)));
        assert!(!valid_passphrase("short"));
        assert!(valid_passphrase("long enough"));
        assert!(valid_passphrase(""));
        assert!(!valid_passphrase("with\nnewline"));
    }

    #[test]
    fn wifi_profile_names_and_bodies_are_deterministic() {
        assert_eq!(wifi_profile_name("Home", true), "Home.psk");
        assert_eq!(wifi_profile_name("Home", false), "Home.open");
        assert_eq!(
            wifi_profile_body("secret pass"),
            "[Security]\nPassphrase=secret pass\n"
        );
        assert_eq!(wifi_profile_body(""), "[Settings]\nAutoConnect=true\n");
    }

    #[test]
    fn firewall_script_replaces_only_the_app_port_set() {
        let mut state = State::default();
        assert_eq!(nft_script(&state), "flush set inet rumahl app_ports\n");
        state.routes.insert(
            installation().to_owned(),
            AppRoute {
                public: 30443,
                upstream: None,
            },
        );
        state.routes.insert(
            "01990000-0000-7000-8000-000000000002".to_owned(),
            AppRoute {
                public: 30001,
                upstream: None,
            },
        );
        assert_eq!(
            nft_script(&state),
            "flush set inet rumahl app_ports\nadd element inet rumahl app_ports { 30001, 30443 }\n"
        );
    }

    #[test]
    fn egress_script_replaces_both_scoped_sets() {
        assert_eq!(
            egress_script(&[], &[]),
            "flush set inet rumahl egress_internet\nflush set inet rumahl egress_local\n"
        );
        assert_eq!(
            egress_script(
                &["172.20.0.0/16".to_owned()],
                &["172.21.0.0/16".to_owned(), "172.22.0.0/16".to_owned()]
            ),
            "flush set inet rumahl egress_internet\nflush set inet rumahl egress_local\n\
             add element inet rumahl egress_internet { 172.20.0.0/16 }\n\
             add element inet rumahl egress_local { 172.21.0.0/16, 172.22.0.0/16 }\n"
        );
    }

    #[test]
    fn sync_egress_reads_container_labels_and_applies_the_matching_sets() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let mut config = config(root);
        std::fs::create_dir_all(&config.state_dir).unwrap();
        let docker = root.join("docker");
        let nft = root.join("nft");
        let log = root.join("nft.log");
        std::fs::write(
            &docker,
            "#!/bin/sh\n\
             case \"$1 $2\" in\n\
               'ps -a') printf '%s\\n' 'internet|rumahl-apps-a' 'local|rumahl-apps-b' 'full|rumahl-apps-c' 'none|rumahl-apps-d' ;;\n\
               'network inspect') case \"$5\" in\n\
                 rumahl-apps-a) echo '172.20.0.0/16 fd00::/64 ' ;;\n\
                 rumahl-apps-b) echo '172.21.0.0/16 ' ;;\n\
                 *) exit 1 ;;\n\
               esac ;;\n\
               *) exit 1 ;;\n\
             esac\n",
        )
        .unwrap();
        std::fs::write(&nft, format!("#!/bin/sh\ncp \"$2\" {}\n", log.display())).unwrap();
        for path in [&docker, &nft] {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        config.docker = docker;
        config.nft = nft;
        sync_egress(&config).unwrap();
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "flush set inet rumahl egress_internet\n\
             flush set inet rumahl egress_local\n\
             add element inet rumahl egress_internet { 172.20.0.0/16 }\n\
             add element inet rumahl egress_local { 172.21.0.0/16 }\n"
        );
    }

    #[test]
    fn sync_egress_fails_closed_on_an_unknown_mode_or_container() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let mut config = config(root);
        std::fs::create_dir_all(&config.state_dir).unwrap();
        let docker = root.join("docker");
        std::fs::write(
            &docker,
            "#!/bin/sh\ncase \"$1 $2\" in 'ps -a') echo 'turbo|rumahl-apps-a' ;; *) exit 1 ;; esac\n",
        )
        .unwrap();
        std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o700)).unwrap();
        config.docker = docker;
        assert!(sync_egress(&config).is_err());

        std::fs::write(
            &config.docker,
            "#!/bin/sh\ncase \"$1 $2\" in 'ps -a') echo 'internet|' ;; *) exit 1 ;; esac\n",
        )
        .unwrap();
        assert!(sync_egress(&config).is_err());
    }

    #[test]
    fn a_missing_firewall_binary_does_not_break_port_publication() {
        let directory = tempfile::tempdir().unwrap();
        let config = config(directory.path());
        let mut state = State::default();
        state.routes.insert(
            installation().to_owned(),
            AppRoute {
                public: 30443,
                upstream: None,
            },
        );
        publish_ports(&config, &state).unwrap();
        let body = std::fs::read_to_string(&config.ports_file).unwrap();
        assert!(body.contains("30443"));
        let script = std::fs::read_to_string(config.state_dir.join("app-ports.nft")).unwrap();
        assert_eq!(script, nft_script(&state));
    }

    #[test]
    fn station_show_reports_state_and_connected_network() {
        let output =
            "Station: wlan0\n\tState: connected\n\tConnected network: Home\n\tScanning: no\n";
        let (state, connected) = parse_station_show(output);
        assert_eq!(state, "connected");
        assert_eq!(connected.as_deref(), Some("Home"));
        let (state, connected) = parse_station_show("Station: wlan0\n\tState: disconnected\n");
        assert_eq!(state, "disconnected");
        assert!(connected.is_none());
    }

    #[test]
    fn wifi_profile_is_written_with_owner_only_permissions() {
        let directory = tempfile::tempdir().unwrap();
        let config = config(directory.path());
        let path = write_wifi_profile(&config, "Home Wifi", "correct horse").unwrap();
        assert_eq!(path, config.iwd_dir.join("Home Wifi.psk"));
        let body = std::fs::read_to_string(&path).unwrap();
        assert_eq!(body, "[Security]\nPassphrase=correct horse\n");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // The open profile replaces the secured one for the same SSID.
        write_wifi_profile(&config, "Home Wifi", "").unwrap();
        assert!(!config.iwd_dir.join("Home Wifi.psk").exists());
        assert!(config.iwd_dir.join("Home Wifi.open").exists());
    }

    #[test]
    fn container_route_generates_a_host_block_and_authenticated_upstream() {
        let directory = tempfile::tempdir().unwrap();
        let config = config(directory.path());
        std::fs::write(&config.hosts_file, "rumahl.home.arpa\n").unwrap();
        let mut state = State::default();
        state.routes.insert(
            installation().to_owned(),
            AppRoute {
                public: 30443,
                upstream: Some(Upstream {
                    host: "172.30.0.2".to_owned(),
                    port: 30001,
                }),
            },
        );

        write_app_conf(&config, &state, installation()).unwrap();
        let body = std::fs::read_to_string(config.app_conf_dir.join("30443.conf")).unwrap();

        assert!(body.contains("listen 443 ssl;"));
        assert!(body.contains(&format!(
            "server_name {}.apps.rumahl.home.arpa;",
            installation()
        )));
        assert!(body.contains("proxy_pass http://172.30.0.2:30001;"));
        assert!(body.contains("auth_request /_rumahl/authorize;"));
        assert!(body.contains("add_header Origin-Agent-Cluster \"?1\" always;"));
        assert!(body.contains("clipboard-read=(), clipboard-write=()"));
        assert!(body.contains("proxy_cookie_domain ~.* $host;"));
        assert!(body.contains("proxy_pass http://rumahl_platform;"));
        assert!(body.contains("listen 30443 ssl;"));
    }

    #[test]
    fn static_route_stays_on_the_platform_proxy() {
        let directory = tempfile::tempdir().unwrap();
        let config = config(directory.path());
        std::fs::write(&config.hosts_file, "rumahl.home.arpa\n").unwrap();
        let mut state = State::default();
        state.routes.insert(
            installation().to_owned(),
            AppRoute {
                public: 30444,
                upstream: None,
            },
        );

        write_app_conf(&config, &state, installation()).unwrap();
        let body = std::fs::read_to_string(config.app_conf_dir.join("30444.conf")).unwrap();

        assert!(body.contains("proxy_pass http://rumahl_platform;"));
        assert!(!body.contains("auth_request"));
        assert!(!body.contains("server_name {installation}"));
    }

    #[test]
    fn state_round_trips_and_migrates_the_old_ports_shape() {
        let directory = tempfile::tempdir().unwrap();
        let config = config(directory.path());
        std::fs::create_dir_all(&config.state_dir).unwrap();
        let mut state = State::default();
        state.routes.insert(
            installation().to_owned(),
            AppRoute {
                public: 30445,
                upstream: Some(Upstream {
                    host: "172.30.0.3".to_owned(),
                    port: 30002,
                }),
            },
        );
        save_state(&config, &state).unwrap();
        let restored = load_state(&config).unwrap();
        assert_eq!(restored.routes, state.routes);

        std::fs::write(
            config.state_dir.join("app-ports.json"),
            format!(r#"{{"ports":{{"{}":30446}}}}"#, installation()),
        )
        .unwrap();
        let migrated = load_state(&config).unwrap();
        assert_eq!(
            migrated.routes.get(installation()),
            Some(&AppRoute {
                public: 30446,
                upstream: None
            })
        );
    }

    #[test]
    fn upstream_must_be_a_private_container_address() {
        let directory = tempfile::tempdir().unwrap();
        let config = config(directory.path());
        std::fs::create_dir_all(&config.state_dir).unwrap();
        let mut state = State::default();
        for (host, port) in [("127.0.0.1", 30448), ("8.8.8.8", 30448), ("172.30.0.2", 80)] {
            assert!(set_upstream(&config, &mut state, installation(), host, port).is_err());
        }
        set_upstream(&config, &mut state, installation(), "172.30.0.2", 30448).unwrap();
        assert_eq!(
            state.routes.get(installation()).unwrap().upstream,
            Some(Upstream {
                host: "172.30.0.2".to_owned(),
                port: 30448
            })
        );
    }

    fn interfaces() -> Vec<String> {
        vec!["eth0".to_owned()]
    }

    #[test]
    fn physical_interface_scan_ignores_bridges_and_loopback() {
        let directory = tempfile::tempdir().unwrap();
        let base = directory.path();
        for name in ["eth0", "lo", "docker0"] {
            std::fs::create_dir_all(base.join(name)).unwrap();
        }
        std::fs::create_dir_all(base.join("eth0/device")).unwrap();
        std::fs::create_dir_all(base.join("lo/device")).unwrap();
        // docker0 is a bridge and has no `device` link.
        assert_eq!(physical_interfaces_from(base), vec!["eth0"]);
    }

    #[test]
    fn network_requests_are_validated() {
        let interfaces = interfaces();
        let dhcp = serde_json::json!({"interface": "eth0", "mode": "dhcp"});
        let parsed = parse_network_request(&dhcp, &interfaces).unwrap();
        assert_eq!(parsed.mode, "dhcp");
        assert_eq!(parsed.interface, "eth0");
        assert!(parsed.address.is_none());

        let fixed = serde_json::json!({
            "interface": "eth0",
            "mode": "static",
            "address": "192.168.1.50/24",
            "gateway": "192.168.1.1",
            "dns": ["1.1.1.1", "9.9.9.9"],
        });
        let parsed = parse_network_request(&fixed, &interfaces).unwrap();
        assert_eq!(parsed.address.as_deref(), Some("192.168.1.50/24"));
        assert_eq!(parsed.gateway.as_deref(), Some("192.168.1.1"));
        assert_eq!(parsed.dns, vec!["1.1.1.1", "9.9.9.9"]);

        for bad in [
            serde_json::json!({"interface": "wlan9", "mode": "dhcp"}),
            serde_json::json!({"interface": "eth0", "mode": "magic"}),
            serde_json::json!({"interface": "eth0", "mode": "static", "address": "169.254.1.1/16"}),
            serde_json::json!({"interface": "eth0", "mode": "static", "address": "192.168.1.50/33"}),
            serde_json::json!({"interface": "eth0", "mode": "static", "address": "192.168.1.50/24", "gateway": "10.0.0.1"}),
            serde_json::json!({"interface": "eth0", "mode": "static", "address": "192.168.1.50/24", "dns": ["not-an-ip"]}),
            serde_json::json!({"interface": "eth0", "mode": "static", "address": "192.168.1.50/24", "dns": ["1.1.1.1", "1.0.0.1", "9.9.9.9", "8.8.8.8"]}),
        ] {
            assert!(parse_network_request(&bad, &interfaces).is_err(), "{bad}");
        }
    }

    #[test]
    fn static_configuration_round_trips_and_dhcp_removes_the_file() {
        let directory = tempfile::tempdir().unwrap();
        let config = config(directory.path());
        std::fs::create_dir_all(&config.network_dir).unwrap();
        let network = NetworkConfig {
            interface: "eth0".to_owned(),
            mode: "static".to_owned(),
            address: Some("192.168.1.50/24".to_owned()),
            gateway: Some("192.168.1.1".to_owned()),
            dns: vec!["1.1.1.1".to_owned()],
        };
        write_network_file(&config, &network).unwrap();
        save_network(&config, &network).unwrap();
        assert!(persistent_network_path(&config).is_file());
        assert!(static_network_path(&config).is_file());
        let body = std::fs::read_to_string(static_network_path(&config)).unwrap();
        assert!(body.contains("Name=eth0"));
        assert!(body.contains("DHCP=no"));
        assert!(body.contains("Address=192.168.1.50/24"));
        assert!(body.contains("Gateway=192.168.1.1"));
        assert!(body.contains("DNS=1.1.1.1"));
        assert_eq!(load_network(&config, &interfaces()), network);

        let dhcp = NetworkConfig {
            interface: "eth0".to_owned(),
            mode: "dhcp".to_owned(),
            address: None,
            gateway: None,
            dns: Vec::new(),
        };
        write_network_file(&config, &dhcp).unwrap();
        save_network(&config, &dhcp).unwrap();
        assert!(!static_network_path(&config).exists());
        assert!(!persistent_network_path(&config).exists());
        assert_eq!(load_network(&config, &interfaces()), dhcp);
    }

    #[test]
    fn missing_generated_file_falls_back_to_dhcp() {
        let directory = tempfile::tempdir().unwrap();
        let config = config(directory.path());
        std::fs::create_dir_all(&config.state_dir).unwrap();
        let network = NetworkConfig {
            interface: "eth0".to_owned(),
            mode: "static".to_owned(),
            address: Some("192.168.1.50/24".to_owned()),
            gateway: None,
            dns: Vec::new(),
        };
        save_network(&config, &network).unwrap();
        assert_eq!(load_network(&config, &interfaces()).mode, "dhcp");
    }
}
