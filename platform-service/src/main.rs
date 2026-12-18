use axum::{
    body::Body,
    extract::Request,
    http::{HeaderValue, StatusCode},
    middleware::{self, Next},
    response::Response,
    routing::get,
};
use rumahl_platform_service::*;
use rumahl_platform_web::{
    GatewayConfig, GatewayState, InMemoryShellEvents, RegisteredStreamProvider, StreamAccess,
    router, serve_router,
};
use rumahl_ui_contracts::{ShellEvent, SystemState};
use std::{
    env,
    io::{IsTerminal, Read},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use zeroize::Zeroizing;

fn main() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(16)
        .enable_all()
        .build()
        .expect("platform runtime could not start");
    if let Err(error) = runtime.block_on(run()) {
        eprintln!("rumahl platform: {error}");
        let mut source = error.source();
        while let Some(cause) = source {
            eprintln!("  caused by: {cause}");
            source = cause.source();
        }
        std::process::exit(1);
    }
}

fn required(name: &str) -> Result<String, ServiceError> {
    env::var(name).map_err(|_| std::io::Error::other(format!("missing {name}")).into())
}
fn private_directory(path: &std::path::Path) -> Result<(), ServiceError> {
    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_dir() || meta.file_type().is_symlink() || meta.permissions().mode() & 0o077 != 0 {
        return Err(
            std::io::Error::other("state directory must already exist with mode 0700").into(),
        );
    }
    Ok(())
}

/// The Host header may carry an explicit port when the appliance is reached
/// through a forwarded non-default port (for example QEMU's 8443). The shell
/// allowlist stores bare host names, so compare without the port while keeping
/// IPv6 brackets intact.
fn valid_device_hostname(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 63
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !value.starts_with('-')
        && !value.ends_with('-')
}

fn authority_without_port(authority: &str) -> &str {
    if authority.starts_with('[')
        && let Some(end) = authority.find(']')
    {
        return &authority[..=end];
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') && port.parse::<u16>().is_ok() => host,
        _ => authority,
    }
}

/// Returns the public recovery reason while a restart/shutdown intent written
/// by the privileged host broker is fresh. Used to send every open browser
/// (including new navigations) to the clean handover screen.
fn active_lifecycle_reason(state_dir: &std::path::Path) -> Option<&'static str> {
    let path = state_dir.join("lifecycle");
    let fresh = std::fs::metadata(&path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age.as_secs() < 300);
    if !fresh {
        return None;
    }
    match std::fs::read_to_string(&path).ok()?.trim() {
        "shutting-down" => Some("poweroff"),
        "restarting" => Some("restart"),
        _ => None,
    }
}

fn is_document_navigation(request: &Request) -> bool {
    let method = request.method();
    if method != axum::http::Method::GET && method != axum::http::Method::HEAD {
        return false;
    }
    request
        .headers()
        .get(axum::http::header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .to_ascii_lowercase()
                .split(',')
                .any(|part| part.trim().starts_with("text/html"))
        })
}

/// Device addresses published by rumahl-hosts.service. The platform sandbox
/// blocks netlink, so interface enumeration is only a fallback for hosts that
/// do not run that service.
fn configured_device_ips() -> Vec<std::net::IpAddr> {
    let path = env::var("RUMAHL_DEVICE_IPS_FILE").unwrap_or_else(|_| "/run/rumahl/ips".to_owned());
    match std::fs::read_to_string(path) {
        Ok(value) => value
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .filter_map(|line| line.parse().ok())
            .collect(),
        Err(_) => local_unicast_addresses(),
    }
}

/// Current non-loopback unicast IPv4/IPv6 addresses of this device.
fn local_unicast_addresses() -> Vec<std::net::IpAddr> {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    let mut addresses = Vec::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // Safety: getifaddrs fills a NULL-terminated list owned by libc, which
    // freeifaddrs releases exactly once below.
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return addresses;
    }
    let mut current = list;
    while !current.is_null() {
        let entry = unsafe { &*current };
        let address = entry.ifa_addr;
        if !address.is_null() {
            match unsafe { (*address).sa_family } as i32 {
                libc::AF_INET => {
                    let raw = unsafe { &*(address as *const libc::sockaddr_in) };
                    let ip = Ipv4Addr::from(u32::from_be(raw.sin_addr.s_addr));
                    if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() {
                        addresses.push(IpAddr::V4(ip));
                    }
                }
                libc::AF_INET6 => {
                    let raw = unsafe { &*(address as *const libc::sockaddr_in6) };
                    let ip = Ipv6Addr::from(raw.sin6_addr.s6_addr);
                    let link_local = ip
                        .segments()
                        .first()
                        .is_some_and(|segment| segment & 0xffc0 == 0xfe80);
                    if !ip.is_loopback()
                        && !ip.is_unspecified()
                        && !link_local
                        && ip.to_ipv4_mapped().is_none()
                    {
                        addresses.push(IpAddr::V6(ip));
                    }
                }
                _ => {}
            }
        }
        current = entry.ifa_next;
    }
    unsafe { libc::freeifaddrs(list) };
    addresses.sort();
    addresses.dedup();
    addresses
}

/// Builds the field-encryption key provider from the TPM environment, if set.
/// A deployment without TPM stores file content as plaintext.
fn optional_key_provider() -> Option<Arc<dyn rumahl_persistence_sqlite::FieldKeyProvider>> {
    // The platform unit runs with PrivateDevices=yes, so the TPM device is
    // normally hidden. Never hand out a provider that cannot unseal: every
    // write would fail with Service Unavailable.
    if !std::path::Path::new("/dev/tpmrm0").exists()
        && !std::path::Path::new("/dev/tpm0").exists()
    {
        return None;
    }
    let executable = env::var("RUMAHL_TPM2_EXECUTABLE").ok()?;
    if !std::path::Path::new(&executable).is_file() {
        return None;
    }
    let key_id = rumahl_persistence_sqlite::SecretEncryptionKeyId::parse(
        env::var("RUMAHL_SECRET_KEY_ID").ok()?,
    )
    .ok()?;
    let object =
        rumahl_platform_buildroot::Tpm2Object::parse(&env::var("RUMAHL_SECRET_KEY_OBJECT").ok()?)
            .ok()?;
    let authorization = match env::var("RUMAHL_SECRET_KEY_POLICY_SESSION") {
        Ok(value) if !value.is_empty() => {
            rumahl_platform_buildroot::Tpm2Authorization::PolicySession(PathBuf::from(value))
        }
        _ => rumahl_platform_buildroot::Tpm2Authorization::Passwordless,
    };
    let sealed =
        rumahl_platform_buildroot::Tpm2SealedKey::new(key_id.clone(), object, authorization)
            .ok()?;
    let provider = rumahl_platform_buildroot::Tpm2UnsealKeyProvider::new(executable, key_id, [sealed])
        .ok()?;
    // Validate once at startup; an unprovisioned or broken TPM must fall back
    // to the local state key instead of failing every later file write.
    use rumahl_persistence_sqlite::SecretEncryptionKeyProvider;
    if let Err(error) = provider.active_key() {
        eprintln!("rumahl platform: TPM unseal unavailable ({error}); using local state key");
        return None;
    }
    Some(Arc::new(provider) as Arc<dyn rumahl_persistence_sqlite::FieldKeyProvider>)
}

fn local_field_key_provider(
    state_dir: &std::path::Path,
) -> Result<Arc<dyn rumahl_persistence_sqlite::FieldKeyProvider>, ServiceError> {
    let key_dir = state_dir.join("keys");
    std::fs::create_dir_all(&key_dir)?;
    std::fs::set_permissions(&key_dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(Arc::new(
        rumahl_persistence_sqlite::LocalFieldKeyProvider::open_or_create(key_dir.join("field.key"))?,
    ))
}

/// The key provider for file content: the TPM provider unless the deployment
/// explicitly disabled file encryption. Serving and migration share it, so a
/// migration always seals exactly like the running platform.
fn file_key_provider() -> Option<Arc<dyn rumahl_persistence_sqlite::FieldKeyProvider>> {
    if env::var("RUMAHL_FILE_ENCRYPTION").as_deref() == Ok("off") {
        None
    } else {
        optional_key_provider()
    }
}

async fn run() -> Result<(), ServiceError> {
    let args: Vec<String> = env::args().skip(1).collect();
    // Recovery credentials are provisioned once during setup and are
    // independent of the account database. Handle them before opening any
    // user-system storage so a damaged user database cannot block setup.
    if args.first().map(String::as_str) == Some("generate-recovery-password") {
        if args.len() != 1 {
            return Err(std::io::Error::other("usage: generate-recovery-password").into());
        }
        let path = rumahl_platform_web::auth_file_path_from_env();
        let password = rumahl_platform_web::generate_password_file(&path)?;
        println!("{password}");
        return Ok(());
    }
    if args.first().map(String::as_str) == Some("set-recovery-password") {
        if args.len() != 2 || args[1] != "--password-stdin" || std::io::stdin().is_terminal() {
            return Err(std::io::Error::other(
                "usage: set-recovery-password --password-stdin (pipe from a hidden prompt)",
            )
            .into());
        }
        let mut password = Zeroizing::new(String::new());
        std::io::stdin().take(8193).read_to_string(&mut password)?;
        if password.len() > 8192 {
            return Err(std::io::Error::other("password input too large").into());
        }
        if password.ends_with('\n') {
            password.pop();
            if password.ends_with('\r') {
                password.pop();
            }
        }
        let path = rumahl_platform_web::auth_file_path_from_env();
        rumahl_platform_web::write_password_file(&path, &password)?;
        println!("Recovery password saved.");
        return Ok(());
    }
    // The web availability guard verifies the independent recovery password
    // through this small CLI mode while the platform service is stopped or
    // failed. It runs before state access so a damaged account database cannot
    // block the fallback recovery login.
    if args.as_slice() == ["verify-recovery-password"] {
        let path = rumahl_platform_web::auth_file_path_from_env();
        let auth = rumahl_platform_web::RecoveryAuth::new(path);
        let mut password = Zeroizing::new(String::new());
        std::io::stdin().take(8193).read_to_string(&mut password)?;
        if password.len() > 8192 {
            println!("{{\"ok\":false,\"error\":\"invalid-recovery-password\"}}");
            return Ok(());
        }
        if password.ends_with('\n') {
            password.pop();
            if password.ends_with('\r') {
                password.pop();
            }
        }
        let document = match auth.verify_password(&password) {
            Ok(()) => serde_json::json!({ "ok": true }),
            Err(rumahl_platform_web::RecoveryAuthError::Invalid) => {
                serde_json::json!({ "ok": false, "error": "invalid-recovery-password" })
            }
            Err(rumahl_platform_web::RecoveryAuthError::Throttled { .. }) => {
                serde_json::json!({ "ok": false, "error": "too-many-attempts" })
            }
            Err(rumahl_platform_web::RecoveryAuthError::NotConfigured) => {
                serde_json::json!({ "ok": false, "error": "recovery-password-not-configured" })
            }
            Err(rumahl_platform_web::RecoveryAuthError::Unavailable) => {
                serde_json::json!({ "ok": false, "error": "recovery-auth-unavailable" })
            }
        };
        println!("{document}");
        return Ok(());
    }
    let state_dir = PathBuf::from(required("RUMAHL_STATE_DIR")?);
    if !state_dir.is_absolute() {
        return Err(std::io::Error::other("state directory must be absolute").into());
    }
    private_directory(&state_dir)?;
    // A stale stop-intent from a previous run must never label a fresh start.
    let _ = std::fs::remove_file(state_dir.join("lifecycle"));
    let accounts = state_dir.join("accounts.sqlite");
    // A rollback must be able to restore older schema snapshots even while the
    // current databases were migrated by a newer slot. This command therefore
    // runs before the schema guard below.
    if args.first().map(String::as_str) == Some("restore-databases") {
        if args.len() != 2 {
            return Err(std::io::Error::other("usage: restore-databases BACKUP_DIR").into());
        }
        rumahl_platform_service::restore_state_databases(
            std::path::Path::new(&args[1]),
            &state_dir,
        )?;
        println!("State databases restored.");
        return Ok(());
    }
    // Refuse a database written by a newer binary before any provider opens it.
    for database in [
        accounts.clone(),
        state_dir.join("platform.sqlite"),
        state_dir.join("preferences.sqlite"),
        state_dir.join("files.sqlite"),
        state_dir.join("files-index.sqlite"),
    ] {
        rumahl_persistence_sqlite::verify_schema(&database).map_err(|error| {
            std::io::Error::other(format!("database schema check failed: {error}"))
        })?;
    }
    if args.first().map(String::as_str) == Some("provision-account") {
        if args.len() != 4 || args[3] != "--password-stdin" || std::io::stdin().is_terminal() {
            return Err(std::io::Error::other("usage: provision-account USER DISPLAY_NAME --password-stdin (pipe from a hidden prompt)").into());
        }
        let blocklist_path = required("RUMAHL_PASSWORD_BLOCKLIST")?;
        let blocklist = std::fs::read_to_string(blocklist_path)?;
        if blocklist.trim().is_empty() {
            return Err(std::io::Error::other("password blocklist is empty").into());
        }
        let mut password = Zeroizing::new(String::new());
        std::io::stdin().take(8193).read_to_string(&mut password)?;
        if password.len() > 8192 {
            return Err(std::io::Error::other("password input too large").into());
        }
        if password.ends_with('\n') {
            password.pop();
            if password.ends_with('\r') {
                password.pop();
            }
        }
        provision(
            &accounts,
            &args[1],
            &args[2],
            std::mem::take(&mut *password),
            LocalPasswordBlocklist(blocklist.lines().map(str::to_owned).collect()),
        )?;
        println!("Local account created.");
        return Ok(());
    }
    if args.first().map(String::as_str) == Some("install-package") {
        if args.len() != 2 {
            return Err(std::io::Error::other(
                "usage: install-package PACKAGE_DIR (see install module)",
            )
            .into());
        }
        install::install_package(&state_dir, std::path::Path::new(&args[1]))?;
        return Ok(());
    }
    if args.first().map(String::as_str) == Some("migrate-files") {
        if args.len() != 1 {
            return Err(std::io::Error::other("usage: migrate-files").into());
        }
        let home_root = rumahl_platform_service::user_homes::home_root();
        let report = rumahl_platform_service::file_migration::migrate_files(
            &state_dir,
            &home_root,
            file_key_provider(),
        )
        .map_err(|error| std::io::Error::other(error.to_string()))?;
        println!(
            "Files migrated: {} accounts ({} without a home), {} files, {} folders created, {} existing entries kept, {} grants remapped, {} grants dropped.",
            report.accounts,
            report.skipped,
            report.files,
            report.directories,
            report.existing,
            report.grants_remapped,
            report.grants_dropped
        );
        return Ok(());
    }
    if args.first().map(String::as_str) == Some("backup") {
        if args.len() != 2 {
            return Err(std::io::Error::other("usage: backup DESTINATION_DIR").into());
        }
        backup_state(&state_dir, std::path::Path::new(&args[1]))?;
        println!("State backup written.");
        return Ok(());
    }
    if args.first().map(String::as_str) == Some("backup-databases") {
        if args.len() != 2 {
            return Err(std::io::Error::other("usage: backup-databases DESTINATION_DIR").into());
        }
        rumahl_platform_service::backup_state_databases(
            &state_dir,
            std::path::Path::new(&args[1]),
        )?;
        println!("State database backup written.");
        return Ok(());
    }
    if args.as_slice() != ["serve"] {
        return Err(std::io::Error::other("usage: rumahl-platform-service serve | provision-account | generate-recovery-password | set-recovery-password | backup | backup-databases | restore-databases | install-package").into());
    }
    let build_file = PathBuf::from(required("RUMAHL_CLIENT_BUILD")?);
    let build: serde_json::Value = serde_json::from_slice(&std::fs::read(build_file)?)?;
    let build_id = build
        .get("shellBuildId")
        .and_then(|v| v.as_str())
        .ok_or_else(|| std::io::Error::other("client build ID missing"))?;
    let locale = env::var("RUMAHL_LOCALE").unwrap_or_else(|_| "en".into());
    let platform = state_dir.join("platform.sqlite");
    let primary_origin = required("RUMAHL_PUBLIC_ORIGIN")?;
    let mut config = GatewayConfig::new(&primary_origin, required("RUMAHL_SSR_SOCKET")?)
        .map_err(|_| std::io::Error::other("invalid gateway configuration"))?;
    let primary_host = config
        .public_origin
        .host_str()
        .unwrap_or_default()
        .to_owned();
    let port_suffix = config
        .public_origin
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    // RUMAHL_PUBLIC_HOSTS is a comma-separated allowlist of shell host names.
    // The token IP expands to the device's current unicast addresses, which are
    // always accepted so a device stays reachable when local name resolution
    // is unavailable.
    let mut host_names: Vec<String> = env::var("RUMAHL_PUBLIC_HOSTS")
        .ok()
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|entry| !entry.is_empty() && !entry.eq_ignore_ascii_case("ip"))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if host_names.is_empty() {
        host_names.push(primary_host.clone());
    }
    // The device name chosen during web setup becomes reachable on the local
    // network as <name> and <name>.local after the setup restart.
    if let Ok(raw) = std::fs::read_to_string(state_dir.join("hostname")) {
        let name = raw.trim().to_ascii_lowercase();
        if valid_device_hostname(&name) {
            for candidate in [name.clone(), format!("{name}.local")] {
                if !host_names
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(&candidate))
                {
                    host_names.push(candidate);
                }
            }
        }
    }
    let device_ips = configured_device_ips();
    let authority_for_ip = |ip: &std::net::IpAddr| match ip {
        std::net::IpAddr::V6(_) => format!("[{ip}]"),
        std::net::IpAddr::V4(_) => format!("{ip}"),
    };
    let mut allowed_origins: Vec<String> = Vec::new();
    for host in &host_names {
        allowed_origins.push(format!("https://{host}{port_suffix}"));
        allowed_origins.push(format!("http://{host}{port_suffix}"));
    }
    for ip in &device_ips {
        let authority = authority_for_ip(ip);
        allowed_origins.push(format!("https://{authority}{port_suffix}"));
        allowed_origins.push(format!("http://{authority}{port_suffix}"));
    }
    config
        .add_allowed_origins(allowed_origins)
        .map_err(|_| std::io::Error::other("invalid public host configuration"))?;
    // The address and hostname files are refreshed while the device runs.
    // Reading them on demand means an address that appears after the service
    // started (for example DHCP right after the setup restart) never causes 421.
    config.set_dynamic_host_sources(
        env::var("RUMAHL_DEVICE_HOSTS_FILE").unwrap_or_else(|_| "/run/rumahl/hosts".to_owned()),
        env::var("RUMAHL_DEVICE_IPS_FILE").unwrap_or_else(|_| "/run/rumahl/ips".to_owned()),
    );
    // App hosts use per-host suffixes. RUMAHL_APP_HOST_SUFFIX keeps a single
    // explicit suffix for the primary host for backwards compatibility.
    let mut app_suffixes: Vec<String> = Vec::new();
    if let Ok(explicit) = env::var("RUMAHL_APP_HOST_SUFFIX")
        && !explicit.is_empty()
    {
        app_suffixes.push(explicit);
    }
    for host in &host_names {
        let suffix = format!("apps.{host}");
        if !app_suffixes.contains(&suffix) {
            app_suffixes.push(suffix);
        }
    }
    let app_root = state_dir.join("app-assets");
    // The home is the source of truth for user files: the shell's Files app and
    // consented app access both see the account's real documents. The SQLite
    // store remains only as the rollback for the `migrate-files` upgrade.
    let home_root = rumahl_platform_service::user_homes::home_root();
    let files_index = state_dir.join("files-index.sqlite");
    // Setting secrets and personal file content share the TPM key when it is
    // actually usable, otherwise a random 0600 key under the private state
    // directory. This also keeps uploads working on TPM-less devices and when
    // the platform service cannot access the TPM device.
    let field_key = match file_key_provider() {
        Some(provider) => provider,
        None => local_field_key_provider(&state_dir)?,
    };
    let personal_files: std::sync::Arc<dyn rumahl_core::PersonalFiles> =
        if env::var("RUMAHL_FILE_ENCRYPTION").as_deref() == Ok("off") {
            eprintln!("rumahl platform: file content encryption disabled by configuration");
            Arc::new(rumahl_persistence_sqlite::HomePersonalFiles::open(
                &home_root,
                &accounts,
                &files_index,
            )?)
        } else {
            Arc::new(
                rumahl_persistence_sqlite::HomePersonalFiles::open_encrypted(
                    &home_root,
                    &accounts,
                    &files_index,
                    field_key.clone(),
                )?,
            )
        };
    // Administrative policies resolve from the identity store on every check.
    let policies: Arc<dyn rumahl_platform_web::PolicyEngine> =
        Arc::new(rumahl_platform_service::policy_engine::LocalPolicyEngine::open(&accounts)?);
    let apps_provider = apps::PersistentApps::open(&accounts, &platform, app_root)?
        .with_account_roles(&accounts)?
        .with_personal_files(personal_files.clone());
    // The displayed budget follows the same precedence as the enforced one:
    // an explicit deployment override, then the live device policy. Without
    // an override the effective budget grows dynamically with free disk space.
    let apps_provider = match apps::storage_quota_override() {
        Some(quota) => apps_provider.with_storage_quota(quota),
        None => {
            let policy_engine = policies.clone();
            apps_provider.with_storage_quota_resolver(Arc::new(move || {
                policy_engine.app_storage_quota()
            }))
        }
    };
    let apps_provider = match apps_data_root() {
        Some(data_root) => apps_provider.with_data_root(data_root)?,
        None => apps_provider,
    };
    let app_settings = Arc::new(rumahl_persistence_sqlite::SqliteAppSettings::open(
        state_dir.join("platform.sqlite"),
        field_key,
    )?);
    let app_network = Arc::new(rumahl_persistence_sqlite::SqliteNetworkGrants::open(
        state_dir.join("platform.sqlite"),
    )?);
    let apps_provider = apps_provider.with_app_configuration(app_settings, app_network);
    // Runtime status/start/stop through the supervisor when it is configured;
    // otherwise the runtime API stays fail-closed (503). The same channel
    // registry receives live app channels for background event delivery.
    let runtime_channels = Arc::new(rumahl_core::RuntimeChannelRegistry::new());
    let apps_provider = match install::runtime_adapters_from_env(&runtime_channels, &state_dir) {
        Some(adapters) => apps_provider.with_runtime_adapters(adapters),
        None => apps_provider,
    };
    // Optional native streamed apps. The provider is shared with the gateway,
    // while the supervisor owns the engine process and its private socket.
    let stream_provider = Arc::new(RegisteredStreamProvider::new());
    stream_provider.enable_file_picker(personal_files.clone(), policies.clone());
    stream_provider.set_notification_root(state_dir.join("runtime-notifications"));
    stream_provider.set_subapp_index(state_dir.join("runtime-subapps"));
    if let Some(root) = env::var_os("RUMAHL_APPS_ROOT") {
        stream_provider.set_subapp_profiles(PathBuf::from(root));
    }
    let stream_access = Arc::new(StreamAccess::new(stream_provider.clone()));
    let apps_provider =
        match rumahl_platform_service::stream_supervisor::LocalStreamSupervisor::from_env(
            stream_provider.clone(),
        ) {
            Some(supervisor) => apps_provider.with_stream_supervisor(supervisor),
            None => apps_provider,
        };
    let app_ports: Option<Arc<dyn rumahl_platform_web::AppPortProvider>> = match (
        env::var("RUMAHL_HOST_CONFIG_SOCKET"),
        env::var("RUMAHL_APP_PORTS_FILE"),
    ) {
        (Ok(socket), Ok(ports_file)) => {
            let socket = PathBuf::from(socket);
            let ports_file = PathBuf::from(ports_file);
            if socket.is_absolute() && ports_file.is_absolute() {
                Some(Arc::new(
                    rumahl_platform_service::app_ports::BrokerAppPorts::new(socket, ports_file),
                ))
            } else {
                None
            }
        }
        _ => None,
    };
    let apps = Arc::new(
        rumahl_platform_web::AppAccess::new(
            Arc::new(apps_provider),
            &config.public_origin,
            &config.allowed_origins,
            &app_suffixes,
            app_ports,
        )
        .map_err(|_| std::io::Error::other("invalid app host configuration"))?
        .with_policies(policies.clone()),
    );
    // Start all apps whose effective lifecycle is always-on at system boot.
    // Docker's restart policy handles crashes; this reconciliation also covers
    // containers that were stopped before a reboot or created before the
    // always-on override was applied. Recovery boot keeps apps off.
    let recovery_boot = rumahl_platform_web::recovery_boot();
    if !recovery_boot {
        let autostart_apps = apps.clone();
        let autostart_state_dir = state_dir.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(5)).await;
            for _ in 0..8 {
                let apps = autostart_apps.clone();
                let state_dir = autostart_state_dir.clone();
                let outcome = tokio::task::spawn_blocking(move || {
                    let settings =
                        rumahl_platform_web::load_recovery_settings(Some(&state_dir));
                    if settings.safe_mode {
                        return Ok::<bool, rumahl_platform_web::AppAccessError>(true);
                    }
                    let catalog = apps.scoped_catalog(
                        rumahl_platform_web::AppAccessScope::Recovery,
                    )?;
                    let mut pending = false;
                    for app in catalog.into_iter().filter(|app| {
                        app.runtime == "container" && app.lifecycle == "always-on"
                    }) {
                        if rumahl_platform_web::recovery_app_disabled(&settings, &app.id) {
                            continue;
                        }
                        let installation = app.installation_id.to_string();
                        match apps.scoped_runtime(
                            rumahl_platform_web::AppAccessScope::Recovery,
                            &app.id,
                            &installation,
                            rumahl_platform_web::RuntimeAction::Status,
                        ) {
                            Ok(rumahl_platform_web::RuntimeState::Running) => {}
                            Ok(rumahl_platform_web::RuntimeState::Stopped) => {
                                if apps
                                    .scoped_runtime(
                                        rumahl_platform_web::AppAccessScope::Recovery,
                                        &app.id,
                                        &installation,
                                        rumahl_platform_web::RuntimeAction::Start,
                                    )
                                    .is_err()
                                {
                                    pending = true;
                                }
                            }
                            Err(_) => pending = true,
                        }
                    }
                    Ok(!pending)
                })
                .await;
                match outcome {
                    Ok(Ok(true)) => break,
                    Ok(Ok(false)) | Ok(Err(_)) | Err(_) => {
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                }
            }
        });
    }
    let events = Arc::new(InMemoryShellEvents::new(128));
    // Kept for the shutdown signal: the OS tells every client when it stops.
    let lifecycle_events = events.clone();
    let audit: Arc<dyn rumahl_core::AuditLog> = Arc::new(
        rumahl_persistence_sqlite::SqliteAuditLog::open(state_dir.join("audit.sqlite"))?,
    );
    stream_provider.set_audit(audit.clone());
    let home_root = rumahl_platform_service::user_homes::home_root();
    let linux_login_path = state_dir.join("linux-login.tsv");
    let administration = Arc::new(
        rumahl_platform_service::LocalAdministration::open(&accounts, Some(audit.clone()))?
            .with_home_root(home_root.clone())
            .with_linux_login_file(linux_login_path),
    );
    // Heal missing homes for existing accounts (best effort, never fatal).
    match rumahl_platform_service::user_homes::ensure_account_homes(&accounts, &home_root) {
        Ok(ensured) => eprintln!("rumahl platform: {ensured} account home(s) available"),
        Err(error) => eprintln!("rumahl platform: account homes unavailable: {error}"),
    }
    // App containers reach the OS over this socket; the supervisor mounts it
    // and the token descriptor lives in each app's private data directory.
    match rumahl_platform_service::channel::start(
        rumahl_platform_service::channel::ChannelListener {
            socket: rumahl_platform_service::channel::socket_path(&state_dir),
            registry: Arc::clone(&runtime_channels),
            tokens: Arc::new(rumahl_platform_service::channel::ChannelTokens::in_state(
                &state_dir,
            )),
            files: Some(apps.clone() as Arc<dyn rumahl_platform_web::ChannelFiles>),
            audit: Some(audit.clone()),
        },
    ) {
        Ok(path) => eprintln!(
            "rumahl platform: app channel listening on {}",
            path.display()
        ),
        Err(error) => eprintln!("rumahl platform: app channel unavailable: {error}"),
    }
    record_os_event(
        audit.as_ref(),
        rumahl_core::AuditAction::SystemStarted,
        rumahl_core::AuditOutcome::Success,
        Some("platform"),
    );
    tokio::spawn(ingest_os_events(
        audit.clone(),
        state_dir.join("os-events.jsonl"),
    ));
    tokio::spawn(monitor_sensors(audit.clone()));
    {
        let state_dir = state_dir.clone();
        let accounts = accounts.clone();
        let home_root = home_root.clone();
        let audit = audit.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(2));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                let state_dir = state_dir.clone();
                let accounts = accounts.clone();
                let home_root = home_root.clone();
                let audit = audit.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    rumahl_platform_service::linux_sync::sync_from_linux(
                        &state_dir,
                        &accounts,
                        &home_root,
                        Some(&audit),
                    )
                })
                .await;
            }
        });
    }
    let blocklist_path = env::var_os("RUMAHL_PASSWORD_BLOCKLIST")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| state_dir.join("password-blocklist.txt"));
    let device_setup = LocalDeviceSetup::new(
        state_dir.clone(),
        accounts.clone(),
        home_root.clone(),
        rumahl_platform_web::auth_file_path_from_env(),
        blocklist_path,
    );
    let app_operations = Arc::new(rumahl_platform_web::AppOperationManager::new(
        events.clone(),
    ));
    if let Err(error) = rumahl_platform_service::cli_server::start(
        rumahl_platform_service::cli_server::CliContext {
            accounts: accounts.clone(),
            apps: apps.clone(),
            operations: app_operations.clone(),
            audit: audit.clone(),
        },
    ) {
        eprintln!("rumahl platform: CLI control socket unavailable: {error}");
    }
    let shell_host_config = config.clone();
    let lifecycle_state_dir = state_dir.clone();
    let state = GatewayState {
        recovery_auth: Some(Arc::new(rumahl_platform_web::RecoveryAuth::from_env())),
        config,
        backend: shell_backend(&accounts, &platform, build_id, &locale)?,
        browser_sessions: Some(Arc::new(
            LocalBrowserSessions::open(&accounts)?
                .with_audit(audit.clone())
                .with_policies(policies.clone()),
        )),
        admin: Some(administration),
        login_slots: Arc::new(tokio::sync::Semaphore::new(2)),
        events: events.clone(),
        app_operations,
        widgets: Arc::new(NoWidgets),
        streams: Some(stream_access),
        apps: Some(apps.clone()),
        files: Some(personal_files),
        workspace: Some(Arc::new(
            rumahl_persistence_sqlite::SqliteShellPreferences::open(
                state_dir.join("preferences.sqlite"),
            )?,
        )),
        preferences: Some(Arc::new(
            rumahl_persistence_sqlite::SqliteShellPreferences::open(
                state_dir.join("preferences.sqlite"),
            )?,
        )),
        os_mode: Some(Arc::new(AuditedOsModeRepository::new(
            Arc::new(rumahl_persistence_sqlite::SqliteOsModeRepository::open(
                state_dir.join("preferences.sqlite"),
            )?),
            audit.clone(),
        ))),
        policies: Some(policies),
        host_files: Some(Arc::new(
            rumahl_platform_service::host_files::LocalHostFiles::from_environment(&accounts),
        )),
        weather_warnings: Some(Arc::new(
            rumahl_persistence_sqlite::SqliteWeatherWarnings::open(
                state_dir.join("platform.sqlite"),
            )?,
        )),
        oidc: None,
        audit: Some(audit.clone()),
        state_dir: Some(state_dir.clone()),
        platform_config: Some(Arc::new(
            rumahl_platform_web::PlatformConfig::from_environment(),
        )),
        device_setup: Some(Arc::new(device_setup)),
    };
    // Serve every built-in theme stylesheet so the account theme renders on the
    // first paint without a flash of the default theme.
    let mut app = router(state);
    for (path, css) in theme_stylesheets() {
        app = app.route(
            &path,
            get(move || {
                let css = css.clone();
                async move { stylesheet_response(css) }
            }),
        );
    }
    let platform_started = std::time::Instant::now();
    let app = app.layer(middleware::from_fn(move |request: Request, next: Next| {
        let shell_host_config = shell_host_config.clone();
        let apps = apps.clone();
        let lifecycle_state_dir = lifecycle_state_dir.clone();
        async move {
            let host = request
                .headers()
                .get("host")
                .and_then(|h| h.to_str().ok())
                .unwrap_or("")
                .to_owned();
            let scheme = request
                .headers()
                .get("x-forwarded-proto")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.split(',').next())
                .map(|value| value.trim().to_ascii_lowercase())
                .filter(|value| value == "http" || value == "https")
                .unwrap_or_else(|| "https".to_owned());
            if request.headers().get_all("host").iter().count() != 1 {
                return rumahl_platform_web::app_error(rumahl_platform_web::AppAccessError::Denied);
            }
            if apps.accepts_host(&host) {
                if request.method() != axum::http::Method::GET
                    && request.method() != axum::http::Method::HEAD
                {
                    return rumahl_platform_web::app_error(
                        rumahl_platform_web::AppAccessError::Denied,
                    );
                }
                let path = request.uri().path().to_owned();
                if path == "/_rumahl/authorize" {
                    let cookie = request
                        .headers()
                        .get("cookie")
                        .and_then(|value| value.to_str().ok())
                        .map(str::to_owned);
                    let authorizer = apps.clone();
                    let authorize_host = host.clone();
                    let authorize_scheme = scheme.clone();
                    return match tokio::task::spawn_blocking(move || {
                        authorizer.authorize_container_for_scheme(
                            &authorize_host,
                            cookie.as_deref(),
                            &authorize_scheme,
                        )
                    })
                    .await
                    {
                        Ok(Ok(())) => {
                            let mut response = Response::new(Body::empty());
                            *response.status_mut() = StatusCode::NO_CONTENT;
                            response
                        }
                        // auth_request only forwards 401/403; a 404 would make
                        // nginx turn a missing app cookie into a 500.
                        Ok(Err(
                            rumahl_platform_web::AppAccessError::Denied
                            | rumahl_platform_web::AppAccessError::ConsentRequired
                            | rumahl_platform_web::AppAccessError::SystemComponentRequired { .. }
                            | rumahl_platform_web::AppAccessError::Action { .. },
                        )) => {
                            let mut response = Response::new(Body::empty());
                            *response.status_mut() = StatusCode::FORBIDDEN;
                            response
                        }
                        Ok(Err(rumahl_platform_web::AppAccessError::Unavailable)) | Err(_) => {
                            let mut response = Response::new(Body::empty());
                            *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
                            response
                        }
                    };
                }
                let head = request.method() == axum::http::Method::HEAD;
                let loader = apps.clone();
                let load_host = host.clone();
                let load_scheme = scheme.clone();
                return match tokio::task::spawn_blocking(move || {
                    loader.resource_for_scheme(&load_host, &path, &load_scheme)
                })
                .await
                {
                    Ok(Ok(rumahl_platform_web::AppHostResponse::Asset(asset))) => {
                        let mut response = apps.asset_response_for_scheme(&host, asset, &scheme);
                        if head {
                            *response.body_mut() = Body::empty();
                        }
                        response
                    }
                    Ok(Ok(rumahl_platform_web::AppHostResponse::ContainerLaunch {
                        location,
                        cookie,
                    })) => {
                        let mut response = Response::new(Body::empty());
                        *response.status_mut() = StatusCode::SEE_OTHER;
                        let headers = response.headers_mut();
                        if let Ok(value) = HeaderValue::from_str(&location) {
                            headers.insert("location", value);
                        }
                        if let Ok(value) = HeaderValue::from_str(&cookie) {
                            headers.insert("set-cookie", value);
                        }
                        headers.insert("cache-control", HeaderValue::from_static("no-store"));
                        headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
                        response
                    }
                    Ok(Err(error)) => rumahl_platform_web::app_error(error),
                    Err(_) => rumahl_platform_web::app_error(
                        rumahl_platform_web::AppAccessError::Unavailable,
                    ),
                };
            }
            let shell_host = authority_without_port(&host);
            if !shell_host_config.accepts_authority(shell_host) {
                let mut response = Response::new(Body::empty());
                *response.status_mut() = StatusCode::MISDIRECTED_REQUEST;
                return response;
            }
            let path = request.uri().path();
            if recovery_boot
                && is_document_navigation(&request)
                && path != "/recovery"
            {
                let mut response = Response::new(Body::empty());
                *response.status_mut() = StatusCode::FOUND;
                response.headers_mut().insert(
                    axum::http::header::LOCATION,
                    HeaderValue::from_static("/recovery"),
                );
                response.headers_mut().insert(
                    axum::http::header::CACHE_CONTROL,
                    HeaderValue::from_static("no-store"),
                );
                return response;
            }
            // When the desktop renderer has failed or disappeared after boot,
            // hand document navigations over to the Recovery Environment
            // instead of leaving the browser on a dead shell page. The grace
            // period avoids flashing recovery while the renderer starts.
            if !recovery_boot
                && is_document_navigation(&request)
                && platform_started.elapsed() >= Duration::from_secs(20)
                && !shell_host_config.ssr_socket.exists()
                && !matches!(
                    path,
                    "/recovery" | "/offline" | "/login" | "/setup" | "/setup/done"
                )
            {
                let mut response = Response::new(Body::empty());
                *response.status_mut() = StatusCode::FOUND;
                response.headers_mut().insert(
                    axum::http::header::LOCATION,
                    HeaderValue::from_static("/recovery"),
                );
                response.headers_mut().insert(
                    axum::http::header::CACHE_CONTROL,
                    HeaderValue::from_static("no-store"),
                );
                return response;
            }
            if is_document_navigation(&request)
                && path != "/recovery"
                && path != "/offline"
                && let Some(reason) = active_lifecycle_reason(&lifecycle_state_dir)
            {
                let mut response = Response::new(Body::empty());
                *response.status_mut() = StatusCode::FOUND;
                if let Ok(location) = HeaderValue::from_str(&format!("/recovery?reason={reason}")) {
                    response
                        .headers_mut()
                        .insert(axum::http::header::LOCATION, location);
                }
                response.headers_mut().insert(
                    axum::http::header::CACHE_CONTROL,
                    HeaderValue::from_static("no-store"),
                );
                return response;
            }
            next.run(request).await
        }
    }));
    let socket = PathBuf::from(required("RUMAHL_GATEWAY_SOCKET")?);
    let group = match env::var("RUMAHL_GATEWAY_SOCKET_ACCESS").as_deref() {
        Ok("group") => true,
        Ok("owner") | Err(_) => false,
        _ => return Err(std::io::Error::other("socket access must be owner or group").into()),
    };
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        result = serve_router(&socket, app, group) => result.map_err(|error| std::io::Error::other(format!("gateway listener failed: {error:?}")))?,
        _ = terminate.recv() => {},
        _ = tokio::signal::ctrl_c() => {},
    }
    // Tell every connected client that the whole system is stopping (restart or
    // power-off). Only the server knows this; clients never infer it from time.
    lifecycle_events.publish_all(ShellEvent::system_lifecycle(lifecycle_intent(&state_dir)));
    // Give the WebSocket fan-out a moment to flush before the process exits.
    tokio::time::sleep(Duration::from_millis(800)).await;
    record_os_event(
        audit.as_ref(),
        rumahl_core::AuditAction::SystemStopped,
        rumahl_core::AuditOutcome::Success,
        Some("platform"),
    );
    Ok(())
}

/// Records an operating-system level event (boot, services, supervisor,
/// packages). These are always attributed to "rumahl OS" for the user.
fn record_os_event(
    audit: &dyn rumahl_core::AuditLog,
    action: rumahl_core::AuditAction,
    outcome: rumahl_core::AuditOutcome,
    target: Option<&str>,
) {
    let at = rumahl_core::UnixTimestamp::now()
        .unwrap_or_else(|_| rumahl_core::UnixTimestamp::from_seconds(0));
    let base = || rumahl_core::NewAuditEvent::new(at, rumahl_core::AuditActor::Os, action, outcome);
    let event = match target {
        Some(target) => base()
            .with_target(target.to_owned())
            .unwrap_or_else(|_| base()),
        None => base(),
    };
    let _ = audit.record(event);
}

/// Reads the stop intent the host broker writes before stopping the platform
/// (`<state>/lifecycle`, either `restarting` or `shutting-down`). A missing or
/// stale file means a restart, which is the common case for a service stop.
fn lifecycle_intent(state_dir: &std::path::Path) -> SystemState {
    let path = state_dir.join("lifecycle");
    let fresh = std::fs::metadata(&path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age.as_secs() < 300);
    if fresh
        && let Ok(text) = std::fs::read_to_string(&path)
        && text.trim() == "shutting-down"
    {
        return SystemState::ShuttingDown;
    }
    SystemState::Restarting
}

/// Ingests the OS/Buildroot event spool (`os-events.jsonl`): every line the OS
/// layer reports becomes a central audit event, attributed to "rumahl OS".
async fn ingest_os_events(audit: Arc<dyn rumahl_core::AuditLog>, spool: PathBuf) {
    let mut processed = 0usize;
    let mut interval = tokio::time::interval(Duration::from_secs(2));
    loop {
        interval.tick().await;
        let Ok(text) = std::fs::read_to_string(&spool) else {
            continue;
        };
        let lines: Vec<&str> = text.lines().collect();
        if lines.len() <= processed {
            continue;
        }
        for line in &lines[processed..] {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let action = value
                .get("action")
                .and_then(|v| v.as_str())
                .and_then(|s| rumahl_core::AuditAction::parse(s).ok())
                .unwrap_or(rumahl_core::AuditAction::Activity);
            let outcome = value
                .get("outcome")
                .and_then(|v| v.as_str())
                .and_then(|s| rumahl_core::AuditOutcome::parse(s).ok())
                .unwrap_or(rumahl_core::AuditOutcome::Success);
            let target = value.get("target").and_then(|v| v.as_str());
            record_os_event(audit.as_ref(), action, outcome, target);
        }
        processed = lines.len();
    }
}

/// Watches host sensors and records OS events when the level changes, so the
/// activity log and the recovery hub see resource pressure as it happens.
async fn monitor_sensors(audit: Arc<dyn rumahl_core::AuditLog>) {
    let mut last = "information";
    let mut interval = tokio::time::interval(Duration::from_secs(15));
    loop {
        interval.tick().await;
        let level = rumahl_platform_web::read_sensors().level;
        if level == last {
            continue;
        }
        let (action, outcome, target) = match level {
            "error" => (
                rumahl_core::AuditAction::SelfHeal,
                rumahl_core::AuditOutcome::Failure,
                "sensor critical",
            ),
            "warning" => (
                rumahl_core::AuditAction::Maintenance,
                rumahl_core::AuditOutcome::Success,
                "sensor warning",
            ),
            _ => (
                rumahl_core::AuditAction::ServiceRecovered,
                rumahl_core::AuditOutcome::Success,
                "sensor recovered",
            ),
        };
        record_os_event(audit.as_ref(), action, outcome, Some(target));
        last = level;
    }
}

/// Immutable, content-addressed stylesheet response for a built-in theme.
fn stylesheet_response(css: String) -> Response {
    let mut response = Response::new(Body::from(css));
    response.headers_mut().insert(
        "content-type",
        HeaderValue::from_static("text/css; charset=utf-8"),
    );
    response.headers_mut().insert(
        "cache-control",
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    response.headers_mut().insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::{active_lifecycle_reason, authority_without_port, valid_device_hostname};

    #[test]
    fn lifecycle_reason_is_read_only_while_fresh() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(active_lifecycle_reason(dir.path()), None);
        std::fs::write(dir.path().join("lifecycle"), "restarting\n").unwrap();
        assert_eq!(active_lifecycle_reason(dir.path()), Some("restart"));
        std::fs::write(dir.path().join("lifecycle"), "shutting-down\n").unwrap();
        assert_eq!(active_lifecycle_reason(dir.path()), Some("poweroff"));
        std::fs::write(dir.path().join("lifecycle"), "services\n").unwrap();
        assert_eq!(active_lifecycle_reason(dir.path()), None);
    }

    #[test]
    fn authority_without_port_keeps_bare_hosts() {
        assert_eq!(authority_without_port("rumahl.local"), "rumahl.local");
        assert_eq!(authority_without_port("10.0.2.15"), "10.0.2.15");
    }

    #[test]
    fn authority_without_port_strips_forwarded_ports() {
        assert_eq!(authority_without_port("rumahl.local:8443"), "rumahl.local");
        assert_eq!(authority_without_port("10.0.2.15:8443"), "10.0.2.15");
        assert_eq!(authority_without_port("[fe80::1]:8443"), "[fe80::1]");
    }

    #[test]
    fn device_hostname_validation_is_strict() {
        assert!(valid_device_hostname("rumahl"));
        assert!(valid_device_hostname("study-1"));
        assert!(!valid_device_hostname("-study"));
        assert!(!valid_device_hostname("Study"));
        assert!(!valid_device_hostname("study.local"));
        assert!(!valid_device_hostname(""));
    }

    #[test]
    fn authority_without_port_leaves_unbracketed_ipv6_alone() {
        assert_eq!(authority_without_port("fe80::1"), "fe80::1");
        assert_eq!(authority_without_port("[fe80::1]"), "[fe80::1]");
    }
}
