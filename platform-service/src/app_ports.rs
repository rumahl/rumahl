//! Client for the privileged host configuration broker and its read-only port
//! map. The broker owns allocation; this type only reads the published map and
//! asks for a port when an app is launched through a device IP.
use rumahl_platform_web::AppPortProvider;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MAX_RESPONSE: usize = 8192;
const CACHE_TTL: Duration = Duration::from_secs(1);

pub struct BrokerAppPorts {
    socket: PathBuf,
    ports_file: PathBuf,
    cache: Mutex<Option<(Instant, HashMap<String, u16>)>>,
}

impl BrokerAppPorts {
    pub fn new(socket: PathBuf, ports_file: PathBuf) -> Self {
        Self {
            socket,
            ports_file,
            cache: Mutex::new(None),
        }
    }

    /// Reads the broker endpoints from the deployment environment. Missing or
    /// relative paths leave container HTTP endpoints unavailable rather than
    /// guessing a socket.
    pub fn from_env() -> Option<Self> {
        let socket = std::env::var_os("RUMAHL_HOST_CONFIG_SOCKET").map(PathBuf::from)?;
        let ports_file = std::env::var_os("RUMAHL_APP_PORTS_FILE").map(PathBuf::from)?;
        if !socket.is_absolute() || !ports_file.is_absolute() {
            return None;
        }
        Some(Self::new(socket, ports_file))
    }

    /// Registers the supervisor-discovered container address as this
    /// installation's nginx upstream. The broker validates that it is a
    /// private address and rewrites the generated server block.
    pub fn set_upstream(&self, installation: &str, host: &str, port: u16) -> bool {
        let response = self.request(&serde_json::json!({
            "op": "set-upstream",
            "installation": installation,
            "host": host,
            "port": port,
        }));
        let accepted = response
            .as_ref()
            .and_then(|response| response.get("ok").and_then(|value| value.as_bool()))
            == Some(true);
        if let Ok(mut cache) = self.cache.lock() {
            *cache = None;
        }
        accepted
    }

    /// Releases the app's public and upstream ports after uninstall. Returns
    /// false when the broker is unavailable; the caller keeps its own cleanup
    /// authoritative and never treats this as a reason to retain app data.
    pub fn release(&self, installation: &str) -> bool {
        let released = self
            .request(&serde_json::json!({
                "op": "release",
                "installation": installation,
            }))
            .and_then(|response| response.get("ok").and_then(|value| value.as_bool()))
            == Some(true);
        if let Ok(mut cache) = self.cache.lock() {
            *cache = None;
        }
        released
    }

    /// Reconciles the host firewall with the scoped network labels of every
    /// managed container. Returns false when the broker or its firewall
    /// update failed; callers for scoped apps must then fail closed.
    pub fn sync_egress(&self) -> bool {
        self.request(&serde_json::json!({ "op": "sync-egress" }))
            .and_then(|response| response.get("ok").and_then(|value| value.as_bool()))
            == Some(true)
    }

    fn load(&self) -> HashMap<String, u16> {
        let mut cache = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((at, map)) = cache.as_ref()
            && at.elapsed() < CACHE_TTL
        {
            return map.clone();
        }
        let map: HashMap<String, u16> = std::fs::read(&self.ports_file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|value| {
                value
                    .get("ports")
                    .and_then(|ports| ports.as_object())
                    .map(|ports| {
                        ports
                            .iter()
                            .filter_map(|(installation, port)| {
                                port.as_u64()
                                    .and_then(|port| u16::try_from(port).ok())
                                    .map(|port| (installation.clone(), port))
                            })
                            .collect()
                    })
            })
            .unwrap_or_default();
        *cache = Some((Instant::now(), map.clone()));
        map
    }

    fn request(&self, value: &serde_json::Value) -> Option<serde_json::Value> {
        let mut stream = UnixStream::connect(&self.socket).ok()?;
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .ok()?;
        stream
            .set_write_timeout(Some(Duration::from_secs(10)))
            .ok()?;
        serde_json::to_writer(&mut stream, value).ok()?;
        stream.write_all(b"\n").ok()?;
        stream.flush().ok()?;
        let mut response = Vec::new();
        let mut chunk = [0_u8; 1024];
        loop {
            let read = stream.read(&mut chunk).ok()?;
            if read == 0 {
                break;
            }
            response.extend_from_slice(&chunk[..read]);
            if response.len() > MAX_RESPONSE {
                return None;
            }
            if chunk[..read].contains(&b'\n') {
                break;
            }
        }
        serde_json::from_slice(&response).ok()
    }
}

impl AppPortProvider for BrokerAppPorts {
    fn ensure_port(&self, installation: &str) -> Option<u16> {
        if let Some(port) = self.port_for(installation) {
            return Some(port);
        }
        let response = self.request(&serde_json::json!({
            "op": "allocate",
            "installation": installation,
        }))?;
        if response.get("ok").and_then(|value| value.as_bool()) != Some(true) {
            return None;
        }
        let port = response
            .get("port")
            .and_then(|value| value.as_u64())
            .and_then(|port| u16::try_from(port).ok())?;
        if let Ok(mut cache) = self.cache.lock() {
            *cache = None;
        }
        Some(port)
    }

    fn port_for(&self, installation: &str) -> Option<u16> {
        self.load().get(installation).copied()
    }

    fn installation_for_port(&self, port: u16) -> Option<String> {
        self.load()
            .into_iter()
            .find(|(_, candidate)| *candidate == port)
            .map(|(installation, _)| installation)
    }

    fn all_ports(&self) -> Vec<u16> {
        let mut ports: Vec<u16> = self.load().into_values().collect();
        ports.sort_unstable();
        ports.dedup();
        ports
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixListener;

    #[test]
    fn registers_upstreams_and_releases_through_the_broker() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("control.sock");
        let ports_file = directory.path().join("ports.json");
        let listener = UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            for (expected, response) in [
                ("set-upstream", r#"{"ok":true}"#.to_owned()),
                ("release", r#"{"ok":true}"#.to_owned()),
            ] {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let value: serde_json::Value = serde_json::from_str(&line).unwrap();
                assert_eq!(
                    value.get("op").and_then(|value| value.as_str()),
                    Some(expected)
                );
                assert_eq!(
                    value.get("installation").and_then(|value| value.as_str()),
                    Some("01990000-0000-7000-8000-000000000001")
                );
                if expected == "set-upstream" {
                    assert_eq!(
                        value.get("host").and_then(|value| value.as_str()),
                        Some("172.30.0.2")
                    );
                    assert_eq!(
                        value.get("port").and_then(|value| value.as_u64()),
                        Some(30443)
                    );
                }
                use std::io::Write;
                let mut stream = stream;
                stream.write_all(response.as_bytes()).unwrap();
                stream.write_all(b"\n").unwrap();
            }
        });

        let client = BrokerAppPorts::new(socket, ports_file);
        assert!(client.set_upstream("01990000-0000-7000-8000-000000000001", "172.30.0.2", 30443));
        assert!(client.release("01990000-0000-7000-8000-000000000001"));
        server.join().unwrap();

        // A closed broker is never treated as an accepted upstream.
        assert!(!client.set_upstream("01990000-0000-7000-8000-000000000001", "172.30.0.2", 30443));
    }
}
