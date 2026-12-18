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

const MAX_REQUEST: usize = 4096;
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

/// Sends one request with an explicit response deadline when the broker runs
/// a longer privileged operation (for example applying a system update).
pub(crate) fn request_with_timeout(
    payload: &Value,
    timeout: Duration,
) -> Result<Value, HostConfigError> {
    request_at_with_timeout(&socket_path(), payload, timeout)
}

/// Measures an app's data directory through the privileged broker, which can
/// read container-owned files with restrictive modes (0700/0600). Returns
/// `None` when the broker is unavailable (development) so callers can fall
/// back to a local walk; `Some(Err(()))` is a real measurement failure.
pub(crate) fn app_storage_usage(app_id: &str) -> Option<Result<u64, ()>> {
    if app_id.is_empty()
        || app_id.len() > 255
        || app_id == "."
        || app_id == ".."
        || !app_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Some(Err(()));
    }
    match request_with_timeout(
        &serde_json::json!({ "op": "app-storage-usage", "appId": app_id }),
        Duration::from_secs(45),
    ) {
        Ok(value) => {
            if value.get("ok").and_then(Value::as_bool) == Some(true) {
                Some(
                    value
                        .get("bytes")
                        .and_then(Value::as_u64)
                        .ok_or(()),
                )
            } else {
                Some(Err(()))
            }
        }
        Err(HostConfigError::Unavailable) => None,
        Err(_) => Some(Err(())),
    }
}

/// Removes an app's private data directory through the privileged broker.
/// Container-created trees may be owned by arbitrary image UIDs and modes, so
/// the unprivileged platform service delegates deletion to the root broker.
/// Returns `None` when the broker is unavailable (development) and callers
/// should fall back to a local removal.
pub(crate) fn app_data_remove(app_id: &str) -> Option<Result<(), ()>> {
    if app_id.is_empty()
        || app_id.len() > 255
        || app_id == "."
        || app_id == ".."
        || !app_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Some(Err(()));
    }
    match request_with_timeout(
        &serde_json::json!({ "op": "app-data-remove", "appId": app_id }),
        Duration::from_secs(60),
    ) {
        Ok(value) => {
            if value.get("ok").and_then(Value::as_bool) == Some(true) {
                Some(Ok(()))
            } else {
                Some(Err(()))
            }
        }
        Err(HostConfigError::Unavailable) => None,
        Err(_) => Some(Err(())),
    }
}

fn request_at(path: &Path, payload: &Value) -> Result<Value, HostConfigError> {
    request_at_with_timeout(path, payload, READ_TIMEOUT)
}

fn request_at_with_timeout(
    path: &Path,
    payload: &Value,
    timeout: Duration,
) -> Result<Value, HostConfigError> {
    let mut line = serde_json::to_vec(payload).map_err(|_| HostConfigError::Protocol)?;
    if line.len() > MAX_REQUEST {
        return Err(HostConfigError::Protocol);
    }
    line.push(b'\n');

    let stream = UnixStream::connect(path).map_err(|_| HostConfigError::Unavailable)?;
    stream
        .set_read_timeout(Some(timeout))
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
