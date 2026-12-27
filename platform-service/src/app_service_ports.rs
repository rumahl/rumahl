//! Persistent OS-assigned host ports for declared container service ports.
//!
//! Every service port in a signed app manifest gets a stable, unique host port
//! on this device. The manifest's requested host port is only a hint shown in
//! settings; it is never bound automatically. Users can replace an assigned
//! port with a manual choice (including ports below 1024) through the app
//! settings UI. Automatic allocation stays in an unprivileged range, avoids
//! every other app's assigned port, avoids the OS shell ports, avoids the app
//! proxy ports published by the host-config broker, and probes the candidate
//! before writing it so an occupied port can never block installation.
//!
//! The assignment lives in an owner-only JSON file in the private platform
//! state directory. The platform service writes it before starting a runtime
//! and the runtime spec carries the effective host ports to the supervisor.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::net::{Ipv4Addr, Ipv6Addr, TcpListener, UdpSocket};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rumahl_core::{
    AppManifest, ContainerPortProtocol, InstalledApp, InstalledAppSnapshot, RuntimeKind,
};
use serde_json::{Map, Value, json};

pub const APP_SERVICE_PORTS_FILE: &str = "app-service-ports.json";
const APP_SERVICE_PORTS_VERSION: u64 = 1;
const MAX_STORE_BYTES: usize = 512 * 1024;
const MAX_APPS: usize = 512;
const MAX_PORTS_PER_APP: usize = 64;
const MAX_KEY_BYTES: usize = 160;

/// Automatic OS ports stay below Linux's usual ephemeral range so the host
/// config broker's `bind(port 0)` allocation cannot race them. The broker also
/// avoids every port persisted here in both directions.
pub const AUTO_PORT_START: u16 = 20_000;
pub const AUTO_PORT_END: u16 = 29_999;

/// Host ports owned by the OS shell itself. They are never assigned
/// automatically and cannot be assigned manually.
pub const OS_RESERVED_PORTS: &[u16] = &[80, 443];

static STORE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortDefinition {
    pub key: String,
    pub service: String,
    pub container_port: u16,
    pub protocols: Vec<ContainerPortProtocol>,
    pub requested_port: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectivePort {
    pub key: String,
    pub service: String,
    pub container_port: u16,
    pub protocols: Vec<ContainerPortProtocol>,
    pub host_port: u16,
    pub automatic_port: u16,
    pub manual: bool,
    pub requested_port: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortChange {
    pub key: String,
    /// `None` restores the automatic OS-assigned port.
    pub port: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortError {
    pub code: &'static str,
    pub detail: String,
}

impl PortError {
    fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StoredPort {
    auto_port: u16,
    manual_port: Option<u16>,
}

type AppPortMap = BTreeMap<String, BTreeMap<String, StoredPort>>;

fn valid_installation_key(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .chars()
            .all(|character| character.is_ascii_hexdigit() || character == '-')
}

fn valid_mapping_key(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_KEY_BYTES
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b':'))
}

pub fn app_service_ports_path(state_dir: &Path) -> PathBuf {
    state_dir.join(APP_SERVICE_PORTS_FILE)
}

fn read_store(path: &Path) -> AppPortMap {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return AppPortMap::new();
    };
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.len() > MAX_STORE_BYTES as u64
    {
        return AppPortMap::new();
    }
    let Ok(bytes) = std::fs::read(path) else {
        return AppPortMap::new();
    };
    let Ok(document) = serde_json::from_slice::<Value>(&bytes) else {
        return AppPortMap::new();
    };
    if document.get("portsVersion").and_then(Value::as_u64) != Some(APP_SERVICE_PORTS_VERSION) {
        return AppPortMap::new();
    }
    let Some(apps) = document.get("apps").and_then(Value::as_object) else {
        return AppPortMap::new();
    };
    let mut store = AppPortMap::new();
    for (installation, entries) in apps {
        if store.len() >= MAX_APPS || !valid_installation_key(installation) {
            continue;
        }
        let Some(entries) = entries.as_object() else {
            continue;
        };
        let mut ports = BTreeMap::new();
        for (key, value) in entries {
            if ports.len() >= MAX_PORTS_PER_APP || !valid_mapping_key(key) {
                continue;
            }
            let Some(object) = value.as_object() else {
                continue;
            };
            let Some(auto_port) = object
                .get("auto")
                .and_then(Value::as_u64)
                .and_then(|port| u16::try_from(port).ok())
                .filter(|port| *port > 1023)
            else {
                continue;
            };
            let manual_port = object
                .get("manual")
                .and_then(Value::as_u64)
                .and_then(|port| u16::try_from(port).ok())
                .filter(|port| *port > 0);
            ports.insert(
                key.clone(),
                StoredPort {
                    auto_port,
                    manual_port,
                },
            );
        }
        if !ports.is_empty() {
            store.insert(installation.clone(), ports);
        }
    }
    store
}

fn write_store(path: &Path, store: &AppPortMap) -> std::io::Result<()> {
    let Some(parent) = path.parent() else {
        return Err(std::io::Error::other(
            "app port store has no parent directory",
        ));
    };
    std::fs::create_dir_all(parent)?;
    let mut apps = Map::new();
    for (installation, ports) in store.iter().take(MAX_APPS) {
        let mut entries = Map::new();
        for (key, port) in ports.iter().take(MAX_PORTS_PER_APP) {
            let mut value = Map::new();
            value.insert("auto".to_owned(), Value::from(port.auto_port));
            if let Some(manual) = port.manual_port {
                value.insert("manual".to_owned(), Value::from(manual));
            }
            entries.insert(key.clone(), Value::Object(value));
        }
        if !entries.is_empty() {
            apps.insert(installation.clone(), Value::Object(entries));
        }
    }
    let body = serde_json::to_vec(&json!({
        "portsVersion": APP_SERVICE_PORTS_VERSION,
        "apps": Value::Object(apps),
    }))
    .map_err(|_| std::io::Error::other("app port store could not be encoded"))?;
    let temporary = parent.join(format!(".app-service-ports.{}.tmp", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(&body)?;
        file.sync_all()?;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
        std::fs::rename(&temporary, path)?;
        if let Ok(directory) = std::fs::File::open(parent) {
            let _ = directory.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// Groups declared service ports by service + container port. Protocols for
/// the same container port share one host port (for example DNS on 53/tcp and
/// 53/udp), which is what users expect and what Docker can publish together.
pub trait PortOwner {
    fn port_manifest(&self) -> &AppManifest;
    fn port_installation(&self) -> String;
}

impl PortOwner for InstalledApp {
    fn port_manifest(&self) -> &AppManifest {
        self.manifest()
    }

    fn port_installation(&self) -> String {
        self.identity().installation_id().to_string()
    }
}

impl PortOwner for InstalledAppSnapshot {
    fn port_manifest(&self) -> &AppManifest {
        self.manifest()
    }

    fn port_installation(&self) -> String {
        self.installation_id().to_string()
    }
}

pub fn definitions(manifest: &AppManifest) -> Vec<PortDefinition> {
    let mut definitions: Vec<PortDefinition> = Vec::new();
    for service in manifest.runtime().services() {
        for port in service.ports() {
            let key = format!("{}:{}", service.id().as_str(), port.container());
            if let Some(existing) = definitions.iter_mut().find(|entry| entry.key == key) {
                if !existing.protocols.contains(&port.protocol()) {
                    existing.protocols.push(port.protocol());
                }
                if existing
                    .requested_port
                    .is_some_and(|host| host != port.host())
                {
                    existing.requested_port = None;
                }
            } else {
                definitions.push(PortDefinition {
                    key,
                    service: service.id().as_str().to_owned(),
                    container_port: port.container(),
                    protocols: vec![port.protocol()],
                    requested_port: Some(port.host()),
                });
                if definitions.len() >= MAX_PORTS_PER_APP {
                    break;
                }
            }
        }
        if definitions.len() >= MAX_PORTS_PER_APP {
            break;
        }
    }
    for definition in &mut definitions {
        definition
            .protocols
            .sort_by_key(|protocol| protocol.as_str());
    }
    definitions
}

fn reserved_by_os(port: u16) -> bool {
    OS_RESERVED_PORTS.contains(&port)
}

fn tcp_port_available(port: u16) -> bool {
    let in_use = |error: &std::io::Error| error.kind() == std::io::ErrorKind::AddrInUse;
    match TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)) {
        Ok(listener) => drop(listener),
        Err(error) if in_use(&error) => return false,
        Err(_) => {}
    }
    match TcpListener::bind((Ipv6Addr::UNSPECIFIED, port)) {
        Ok(listener) => drop(listener),
        Err(error) if in_use(&error) => return false,
        Err(_) => {}
    }
    true
}

fn udp_port_available(port: u16) -> bool {
    let in_use = |error: &std::io::Error| error.kind() == std::io::ErrorKind::AddrInUse;
    match UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)) {
        Ok(socket) => drop(socket),
        Err(error) if in_use(&error) => return false,
        Err(_) => {}
    }
    match UdpSocket::bind((Ipv6Addr::UNSPECIFIED, port)) {
        Ok(socket) => drop(socket),
        Err(error) if in_use(&error) => return false,
        Err(_) => {}
    }
    true
}

fn port_available(port: u16, protocols: &[ContainerPortProtocol]) -> bool {
    protocols.iter().all(|protocol| match protocol {
        ContainerPortProtocol::Tcp => tcp_port_available(port),
        ContainerPortProtocol::Udp => udp_port_available(port),
    })
}

fn allocate_auto_port(
    used: &BTreeSet<u16>,
    protocols: &[ContainerPortProtocol],
) -> Result<u16, PortError> {
    for port in AUTO_PORT_START..=AUTO_PORT_END {
        if used.contains(&port) || reserved_by_os(port) {
            continue;
        }
        if port_available(port, protocols) {
            return Ok(port);
        }
    }
    Err(PortError::new("app-port-allocation-failed", String::new()))
}

fn effective_ports_locked<A: PortOwner + ?Sized>(
    app: &A,
    state_dir: &Path,
    reserved_ports: &[u16],
    changes: Option<&[PortChange]>,
) -> Result<Vec<EffectivePort>, PortError> {
    if app.port_manifest().runtime().kind() != RuntimeKind::Container {
        return Ok(Vec::new());
    }
    let installation = app.port_installation();
    let definitions = definitions(app.port_manifest());
    let path = app_service_ports_path(state_dir);
    let mut store = read_store(&path);
    let before = store.clone();
    let mut used: BTreeSet<u16> = reserved_ports.iter().copied().collect();
    used.extend(OS_RESERVED_PORTS.iter().copied());
    for entries in store.values() {
        for entry in entries.values() {
            used.insert(entry.auto_port);
            if let Some(manual) = entry.manual_port {
                used.insert(manual);
            }
        }
    }

    let mut entries = store.get(&installation).cloned().unwrap_or_default();
    let definition_keys: BTreeSet<&str> = definitions
        .iter()
        .map(|definition| definition.key.as_str())
        .collect();
    entries.retain(|key, _| definition_keys.contains(key.as_str()));

    for definition in &definitions {
        if entries.contains_key(&definition.key) {
            continue;
        }
        if entries.len() >= MAX_PORTS_PER_APP {
            return Err(PortError::new("app-port-allocation-failed", String::new()));
        }
        let auto_port = allocate_auto_port(&used, &definition.protocols)?;
        used.insert(auto_port);
        entries.insert(
            definition.key.clone(),
            StoredPort {
                auto_port,
                manual_port: None,
            },
        );
    }

    if let Some(changes) = changes {
        let mut seen_keys = BTreeSet::new();
        for change in changes {
            if !seen_keys.insert(change.key.as_str()) {
                return Err(PortError::new("app-port-invalid", String::new()));
            }
            let Some(entry) = entries.get_mut(&change.key) else {
                return Err(PortError::new("app-port-unknown", String::new()));
            };
            match change.port {
                None => entry.manual_port = None,
                Some(port) => {
                    if port == 0 {
                        return Err(PortError::new("app-port-invalid", String::new()));
                    }
                    if reserved_by_os(port) || reserved_ports.contains(&port) {
                        return Err(PortError::new("app-port-reserved", port.to_string()));
                    }
                    if port == entry.auto_port {
                        entry.manual_port = None;
                    } else {
                        entry.manual_port = Some(port);
                    }
                }
            }
        }
    }

    let mut effective: Vec<EffectivePort> = definitions
        .iter()
        .filter_map(|definition| {
            let entry = entries.get(&definition.key)?;
            Some(EffectivePort {
                key: definition.key.clone(),
                service: definition.service.clone(),
                container_port: definition.container_port,
                protocols: definition.protocols.clone(),
                host_port: entry.manual_port.unwrap_or(entry.auto_port),
                automatic_port: entry.auto_port,
                manual: entry.manual_port.is_some(),
                requested_port: definition.requested_port,
            })
        })
        .collect();

    if changes.is_some() {
        // Manual ports must stay unique within this app and must not collide
        // with another installed app's assigned port. Automatic allocation
        // already guarantees the same invariants.
        let mut seen_ports: BTreeMap<u16, &str> = BTreeMap::new();
        for port in &effective {
            if let Some(previous) = seen_ports.insert(port.host_port, port.key.as_str())
                && previous != port.key
            {
                return Err(PortError::new(
                    "app-port-in-use",
                    port.host_port.to_string(),
                ));
            }
        }
        let mut other_used = BTreeSet::new();
        for (other_installation, other_entries) in &store {
            if other_installation == &installation {
                continue;
            }
            for entry in other_entries.values() {
                other_used.insert(entry.auto_port);
                if let Some(manual) = entry.manual_port {
                    other_used.insert(manual);
                }
            }
        }
        for port in &effective {
            if port.manual && other_used.contains(&port.host_port) {
                return Err(PortError::new(
                    "app-port-in-use",
                    port.host_port.to_string(),
                ));
            }
        }
    }

    if entries.is_empty() {
        store.remove(&installation);
    } else {
        store.insert(installation.clone(), entries);
    }
    if store != before {
        write_store(&path, &store)
            .map_err(|_| PortError::new("app-port-save-failed", String::new()))?;
    }
    // Keep deterministic display order: manifest order is already preserved
    // by `definitions` and `filter_map`; sorting only the copy above would
    // disturb that, so no additional sort happens here.
    effective.shrink_to_fit();
    Ok(effective)
}

/// Returns the effective stable ports for one installed app, allocating and
/// persisting automatic ports for mappings that do not have one yet.
pub fn effective_ports<A: PortOwner + ?Sized>(
    app: &A,
    state_dir: &Path,
    reserved_ports: &[u16],
) -> Result<Vec<EffectivePort>, PortError> {
    let _guard = STORE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    effective_ports_locked(app, state_dir, reserved_ports, None)
}

/// Applies manual port choices (`Some(port)`) or restores automatic OS ports
/// (`None`) and returns the resulting effective mappings.
pub fn update_ports<A: PortOwner + ?Sized>(
    app: &A,
    state_dir: &Path,
    reserved_ports: &[u16],
    changes: &[PortChange],
) -> Result<Vec<EffectivePort>, PortError> {
    let _guard = STORE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    effective_ports_locked(app, state_dir, reserved_ports, Some(changes))
}

/// Removes all persisted assignments for an uninstalled app. Best effort.
pub fn clear_installation(state_dir: &Path, installation: &str) {
    if !valid_installation_key(installation) {
        return;
    }
    let _guard = STORE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = app_service_ports_path(state_dir);
    let mut store = read_store(&path);
    if store.remove(installation).is_some() {
        let _ = write_store(&path, &store);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rumahl_core::{
        AppId, AppVersion, ContainerImageReference, ContainerPort, ContainerService, PublisherId,
        RuntimeDescriptor, RuntimeEndpointId, RuntimeEntrypoint, RuntimeEntrypointId,
    };

    fn app_with_service_ports(
        app_id: &str,
        ports: Vec<(u16, u16, ContainerPortProtocol)>,
    ) -> InstalledApp {
        let image = ContainerImageReference::parse(format!(
            "docker.io/library/example@sha256:{}",
            "a".repeat(64)
        ))
        .unwrap();
        let service = ContainerService::new(RuntimeEntrypointId::parse("main").unwrap(), image)
            .with_ports(
                ports
                    .into_iter()
                    .map(|(container, host, protocol)| {
                        ContainerPort::new(container, host, protocol).unwrap()
                    })
                    .collect(),
            );
        let mut runtime = RuntimeDescriptor::container();
        runtime.add_service(service).unwrap();
        runtime
            .add_entrypoint(RuntimeEntrypoint::container_endpoint_for_service(
                RuntimeEntrypointId::parse("web").unwrap(),
                RuntimeEntrypointId::parse("main").unwrap(),
                RuntimeEndpointId::parse("http").unwrap(),
                rumahl_core::ContainerHttpEndpoint::http(8080, "/", None).unwrap(),
            ))
            .unwrap();
        let manifest = AppManifest::new(
            AppId::parse(app_id).unwrap(),
            PublisherId::parse("com.rumahl").unwrap(),
            AppVersion::new(1, 0, 0),
            "Example",
            runtime,
        )
        .unwrap();
        InstalledApp::create(manifest, &rumahl_core::AppManifestValidator::new()).unwrap()
    }

    fn temp_state(tag: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "rumahl-service-ports-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn allocates_stable_unique_ports_and_groups_protocols() {
        let state = temp_state("stable");
        let app = app_with_service_ports(
            "com.example.dns",
            vec![
                (53, 53, ContainerPortProtocol::Udp),
                (53, 53, ContainerPortProtocol::Tcp),
                (3000, 3000, ContainerPortProtocol::Tcp),
            ],
        );
        let first = effective_ports(&app, &state, &[]).unwrap();
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].container_port, 53);
        assert_eq!(
            first[0].protocols,
            vec![ContainerPortProtocol::Tcp, ContainerPortProtocol::Udp]
        );
        assert_eq!(first[0].requested_port, Some(53));
        assert!(first[0].host_port >= AUTO_PORT_START);
        assert!(first[0].host_port <= AUTO_PORT_END);
        assert_ne!(first[0].host_port, first[1].host_port);
        assert!(!first[0].manual);
        // A cancelled manifest host request is never bound automatically.
        assert_ne!(first[0].host_port, 53);
        let second = effective_ports(&app, &state, &[]).unwrap();
        assert_eq!(second, first);
        let metadata = std::fs::metadata(app_service_ports_path(&state)).unwrap();
        assert_eq!(metadata.permissions().mode() & 0o077, 0);
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn manual_ports_are_validated_and_can_be_reset() {
        let state = temp_state("manual");
        let app = app_with_service_ports(
            "com.example.web",
            vec![
                (80, 80, ContainerPortProtocol::Tcp),
                (53, 53, ContainerPortProtocol::Udp),
            ],
        );
        let initial = effective_ports(&app, &state, &[]).unwrap();
        let dns = initial
            .iter()
            .find(|port| port.container_port == 53)
            .unwrap();
        let web = initial
            .iter()
            .find(|port| port.container_port == 80)
            .unwrap();

        let updated = update_ports(
            &app,
            &state,
            &[],
            &[
                PortChange {
                    key: dns.key.clone(),
                    port: Some(53),
                },
                PortChange {
                    key: web.key.clone(),
                    port: Some(53),
                },
            ],
        )
        .unwrap_err();
        assert_eq!(updated.code, "app-port-in-use");

        let reserved = update_ports(
            &app,
            &state,
            &[],
            &[PortChange {
                key: web.key.clone(),
                port: Some(80),
            }],
        )
        .unwrap_err();
        assert_eq!(reserved.code, "app-port-reserved");

        let updated = update_ports(
            &app,
            &state,
            &[],
            &[
                PortChange {
                    key: dns.key.clone(),
                    port: Some(53),
                },
                PortChange {
                    key: web.key.clone(),
                    port: Some(8081),
                },
            ],
        )
        .unwrap();
        assert!(
            updated
                .iter()
                .any(|port| port.container_port == 53 && port.host_port == 53 && port.manual)
        );
        assert!(
            updated
                .iter()
                .any(|port| port.container_port == 80 && port.host_port == 8081 && port.manual)
        );

        let reset = update_ports(
            &app,
            &state,
            &[],
            &[
                PortChange {
                    key: dns.key.clone(),
                    port: None,
                },
                PortChange {
                    key: web.key.clone(),
                    port: None,
                },
            ],
        )
        .unwrap();
        assert!(reset.iter().all(|port| !port.manual));
        assert_eq!(
            reset
                .iter()
                .find(|port| port.container_port == 53)
                .unwrap()
                .host_port,
            dns.automatic_port
        );
        assert_eq!(
            reset
                .iter()
                .find(|port| port.container_port == 80)
                .unwrap()
                .host_port,
            web.automatic_port
        );

        // A different installation cannot take a port assigned to this app.
        let other = app_with_service_ports(
            "com.example.other",
            vec![(3000, 3000, ContainerPortProtocol::Tcp)],
        );
        let other_initial = effective_ports(&other, &state, &[]).unwrap();
        let conflict = update_ports(
            &other,
            &state,
            &[],
            &[PortChange {
                key: other_initial[0].key.clone(),
                port: Some(dns.automatic_port),
            }],
        )
        .unwrap_err();
        assert_eq!(conflict.code, "app-port-in-use");

        let installation = app.installation_id().to_string();
        clear_installation(&state, &installation);
        let cleaned = read_store(&app_service_ports_path(&state));
        assert!(!cleaned.contains_key(&installation));
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn reserved_broker_ports_are_never_auto_assigned_or_manually_chosen() {
        let state = temp_state("broker");
        let app = app_with_service_ports(
            "com.example.relay",
            vec![(9000, 9000, ContainerPortProtocol::Tcp)],
        );
        let reserved = vec![AUTO_PORT_START];
        let ports = effective_ports(&app, &state, &reserved).unwrap();
        assert_ne!(ports[0].host_port, AUTO_PORT_START);
        let error = update_ports(
            &app,
            &state,
            &reserved,
            &[PortChange {
                key: ports[0].key.clone(),
                port: Some(AUTO_PORT_START),
            }],
        )
        .unwrap_err();
        assert_eq!(error.code, "app-port-reserved");
        std::fs::remove_dir_all(state).unwrap();
    }
}
