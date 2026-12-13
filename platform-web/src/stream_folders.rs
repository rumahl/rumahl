//! Per-installation folder choices for streamed apps (for example the browser
//! download directory). The values are standard rumahl OS home folders; the
//! supervisor passes the chosen one to the engine so the app's Downloads path
//! is bind-mounted from that OS directory.
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const DEFAULT_DOWNLOADS: &str = "Downloads";

/// Apps with a user-visible download directory. The folder setting is offered
/// only for these; other streaming apps have no such preference.
pub fn supports_downloads(app_id: &str) -> bool {
    if app_id == "com.rumahl.streamdemo" {
        // The example browser demo, not the generic default-topbar demo.
        return true;
    }
    let id = app_id.to_ascii_lowercase();
    ["chrome", "chromium", "firefox", "brave", "edge", "browser"]
        .iter()
        .any(|needle| id.contains(needle))
}

/// Normalize a home-relative folder path. Accepts `Downloads`,
/// `~/Projects/Downloads` and `/home/rumahl/Projects/Downloads`; rejects
/// absolute paths elsewhere and traversal. The folder need not exist yet; the
/// container adapter creates it before the bind mount.
pub fn normalize(value: &str) -> Option<String> {
    let mut value = value.trim();
    if let Some(rest) = value.strip_prefix("~/") {
        value = rest;
    } else if let Some(rest) = value.strip_prefix("/home/rumahl/") {
        value = rest;
    } else if value.starts_with('/') {
        return None;
    }
    let value = value.trim_matches('/');
    if value.is_empty() || value.len() > 512 {
        return None;
    }
    let mut segments = Vec::new();
    for segment in value.split('/') {
        if segment.is_empty()
            || segment == "."
            || segment == ".."
            || segment.contains('\\')
            || segment.contains('\0')
        {
            return None;
        }
        segments.push(segment);
    }
    Some(segments.join("/"))
}

static LOCK: Mutex<()> = Mutex::new(());

fn store_path(state_dir: &Path) -> PathBuf {
    state_dir.join("stream-folders.json")
}

fn key(user: &str, installation: &str) -> String {
    format!("{user}/{installation}")
}

fn read(path: &Path) -> BTreeMap<String, String> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// The stored downloads folder for an installation, if it is one of the
/// standard home folders.
pub fn load(state_dir: &Path, user: &str, installation: &str) -> Option<String> {
    let _guard = LOCK.lock().ok()?;
    read(&store_path(state_dir))
        .remove(&key(user, installation))
        .and_then(|value| normalize(&value))
}

pub fn save(state_dir: &Path, user: &str, installation: &str, folder: &str) -> io::Result<()> {
    let folder = normalize(folder)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid folder"))?;
    let _guard = LOCK
        .lock()
        .map_err(|_| io::Error::other("stream folder store poisoned"))?;
    let path = store_path(state_dir);
    let mut values = read(&path);
    values.insert(key(user, installation), folder);
    let bytes = serde_json::to_vec(&values).map_err(io::Error::other)?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_home_relative_folder_paths() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        assert_eq!(load(root, "u", "i"), None);
        assert!(save(root, "u", "i", "Documents").is_ok());
        assert_eq!(load(root, "u", "i").as_deref(), Some("Documents"));
        assert!(save(root, "u", "i", "~/Projects/Downloads").is_ok());
        assert_eq!(load(root, "u", "i").as_deref(), Some("Projects/Downloads"));
        assert!(save(root, "u", "i", "/home/rumahl/Web").is_ok());
        assert_eq!(load(root, "u", "i").as_deref(), Some("Web"));
        assert!(save(root, "u", "i", "../../etc").is_err());
        assert!(save(root, "u", "i", "/etc/passwd").is_err());
        assert!(save(root, "u", "i", "").is_err());
        assert_eq!(load(root, "u", "other"), None);
        assert_eq!(load(root, "u", "i").as_deref(), Some("Web"));
    }
}
