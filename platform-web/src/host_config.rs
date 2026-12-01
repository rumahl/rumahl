//! Client for the privileged rumahl-host-config broker.
//!
//! The platform service runs without networking capabilities and without write
//! access to `/etc`, so interface configuration is delegated to the root broker
//! over its Unix socket. Requests are fixed JSON lines; peer authentication is
//! enforced by the broker with SO_PEERCRED.

use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

// Trust metadata can be up to 256 KiB; other requests are tiny.
const MAX_REQUEST: usize = 512 * 1024;
const MAX_RESPONSE: usize = 64 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(20);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostConfigError {
    /// The broker is not installed or not running (for example in development).
    Unavailable,
    /// The broker answered with malformed or oversized output.
    Protocol,
}

fn socket_path() -> PathBuf {
    std::env::var_os("RUMAHL_HOST_CONFIG_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/run/rumahl-host-config/control.sock"))
}

/// Sends one request and returns the broker's JSON response.
pub(crate) fn request(payload: &Value) -> Result<Value, HostConfigError> {
    request_at(&socket_path(), payload)
}

fn request_at(path: &Path, payload: &Value) -> Result<Value, HostConfigError> {
    let mut line = serde_json::to_vec(payload).map_err(|_| HostConfigError::Protocol)?;
    if line.len() > MAX_REQUEST {
        return Err(HostConfigError::Protocol);
    }
    line.push(b'\n');

    let stream = UnixStream::connect(path).map_err(|_| HostConfigError::Unavailable)?;
    stream
        .set_read_timeout(Some(READ_TIMEOUT))
        .map_err(|_| HostConfigError::Unavailable)?;
    stream
        .set_write_timeout(Some(WRITE_TIMEOUT))
        .map_err(|_| HostConfigError::Unavailable)?;
    let mut writer = stream
        .try_clone()
        .map_err(|_| HostConfigError::Unavailable)?;
    writer
        .write_all(&line)
        .map_err(|_| HostConfigError::Unavailable)?;
    writer.flush().map_err(|_| HostConfigError::Unavailable)?;

    let mut reader = BufReader::new(stream);
    let mut response = String::new();
    let read = (&mut reader)
        .take(MAX_RESPONSE as u64)
        .read_line(&mut response)
        .map_err(|_| HostConfigError::Unavailable)?;
    if read == 0 || response.len() >= MAX_RESPONSE {
        return Err(HostConfigError::Protocol);
    }
    serde_json::from_str(&response).map_err(|_| HostConfigError::Protocol)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;

    #[test]
    fn one_json_line_round_trips_over_the_socket() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("control.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, "{\"op\":\"network\"}\n");
            let mut stream = reader.into_inner();
            stream
                .write_all(b"{\"ok\":true,\"interfaces\":[\"eth0\"]}\n")
                .unwrap();
        });
        let value = request_at(&path, &serde_json::json!({"op": "network"})).unwrap();
        server.join().unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(value["interfaces"][0], "eth0");
    }

    #[test]
    fn a_missing_broker_is_reported_as_unavailable() {
        let path = std::env::temp_dir().join(format!("rumahl-missing-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            request_at(&path, &serde_json::json!({"op": "network"})),
            Err(HostConfigError::Unavailable)
        );
    }
}
