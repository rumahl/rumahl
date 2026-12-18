//! Persistent records for the Linux console-login account helper.
//!
//! The appliance root filesystem is read-only. The platform service writes a
//! small private TSV file with the username, display name, SHA-512 crypt
//! verifier and active flag; the root-owned boot helper merges it into the
//! persistent /etc/passwd, /etc/shadow and /etc/group copies on /var.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;

const RESERVED_LINUX_USERS: &[&str] = &[
    "root",
    "daemon",
    "bin",
    "sys",
    "sync",
    "nobody",
    "www-data",
    "mail",
    "news",
    "uucp",
    "operator",
    "man",
    "postmaster",
    "sshd",
    "messagebus",
    "avahi",
    "iwd",
    "polkitd",
    "dbus",
    "nginx",
    "docker",
    "rumahl-platform",
    "rumahl-shell",
    "rumahl-runtime",
];

static WRITE_LOCK: Mutex<()> = Mutex::new(());

fn write_lock() -> io::Result<std::sync::MutexGuard<'static, ()>> {
    WRITE_LOCK
        .lock()
        .map_err(|_| io::Error::other("linux login store lock poisoned"))
}

/// True when a chosen username collides with a system account or service user.
pub(crate) fn reserved_linux_username(username: &str) -> bool {
    if RESERVED_LINUX_USERS.contains(&username) {
        return true;
    }
    fs::read_to_string("/etc/passwd")
        .map(|text| {
            text.lines()
                .filter_map(|line| line.split(':').next())
                .any(|name| name == username)
        })
        .unwrap_or(false)
}

/// Produces a shadow(5) SHA-512 crypt verifier for the Linux console login.
/// The plaintext is passed on stdin and never appears in arguments or logs.
pub(crate) fn password_hash(password: &str) -> io::Result<String> {
    let mut child = Command::new("/usr/bin/openssl")
        .args(["passwd", "-6", "-stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(password.as_bytes())?;
        stdin.write_all(b"\n")?;
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(io::Error::other("openssl passwd failed"));
    }
    let hash = String::from_utf8(output.stdout)
        .map_err(|_| io::Error::other("openssl passwd emitted invalid UTF-8"))?;
    let hash = hash.trim();
    if !hash.starts_with("$6$")
        || hash.len() > 256
        || hash.chars().any(|character| {
            character.is_whitespace() || character == ':' || character.is_control()
        })
    {
        return Err(io::Error::other("invalid Linux password verifier"));
    }
    Ok(hash.to_owned())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LinuxLoginRecord {
    pub username: String,
    pub display_name: String,
    pub password_hash: String,
    pub active: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct LinuxLoginStore {
    path: PathBuf,
}

impl LinuxLoginStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    fn read_map(&self) -> io::Result<BTreeMap<String, LinuxLoginRecord>> {
        let mut records = BTreeMap::new();
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(records),
            Err(error) => return Err(error),
        };
        if text.len() > 128 * 1024 {
            return Err(io::Error::other("linux login record file too large"));
        }
        for raw in text.lines() {
            if raw.trim().is_empty() {
                continue;
            }
            let fields: Vec<&str> = raw.split('\t').collect();
            if fields.len() != 3 && fields.len() != 4 {
                return Err(io::Error::other("invalid linux login record"));
            }
            let username = fields[0].trim().to_ascii_lowercase();
            let display_name = fields[1].trim().to_owned();
            let password_hash = fields[2].trim().to_owned();
            let active = match fields.get(3).copied() {
                None | Some("1") | Some("true") => true,
                Some("0") | Some("false") => false,
                _ => return Err(io::Error::other("invalid linux login active flag")),
            };
            if username.is_empty()
                || username.contains('/')
                || display_name.chars().any(char::is_control)
                || !password_hash.starts_with("$6$")
                || password_hash
                    .chars()
                    .any(|character| character == ':' || character.is_whitespace())
            {
                return Err(io::Error::other("invalid linux login record"));
            }
            records.insert(
                username.clone(),
                LinuxLoginRecord {
                    username,
                    display_name,
                    password_hash,
                    active,
                },
            );
        }
        Ok(records)
    }

    pub(crate) fn record_map(&self) -> io::Result<BTreeMap<String, LinuxLoginRecord>> {
        self.read_map()
    }

    fn write_map(&self, records: &BTreeMap<String, LinuxLoginRecord>) -> io::Result<()> {
        let parent = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("linux login path has no parent"))?;
        fs::create_dir_all(parent)?;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let temporary = parent.join(format!(
            ".{}.{}.{}.tmp",
            self.path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("linux-login"),
            std::process::id(),
            nonce
        ));
        let result = (|| -> io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temporary)?;
            for record in records.values() {
                writeln!(
                    file,
                    "{}\t{}\t{}\t{}",
                    record.username,
                    record.display_name,
                    record.password_hash,
                    if record.active { "1" } else { "0" }
                )?;
            }
            file.sync_all()?;
            fs::rename(&temporary, &self.path)?;
            fs::set_permissions(&self.path, fs::Permissions::from_mode(0o600))?;
            if let Ok(directory) = fs::File::open(parent) {
                let _ = directory.sync_all();
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    pub fn upsert_hash(
        &self,
        username: &str,
        display_name: &str,
        password_hash: &str,
        active: bool,
    ) -> io::Result<()> {
        let _guard = write_lock()?;
        let mut records = self.read_map()?;
        let username = username.trim().to_ascii_lowercase();
        let display_name = display_name.trim().to_owned();
        if username.is_empty()
            || display_name.is_empty()
            || display_name.chars().any(char::is_control)
            || !password_hash.starts_with("$6$")
        {
            return Err(io::Error::other("invalid linux login record"));
        }
        records.insert(
            username.clone(),
            LinuxLoginRecord {
                username,
                display_name,
                password_hash: password_hash.to_owned(),
                active,
            },
        );
        self.write_map(&records)
    }

    pub fn update_identity(
        &self,
        old_username: &str,
        new_username: &str,
        display_name: &str,
        active: bool,
    ) -> io::Result<()> {
        let _guard = write_lock()?;
        let mut records = self.read_map()?;
        let old_key = old_username.trim().to_ascii_lowercase();
        let new_key = new_username.trim().to_ascii_lowercase();
        let display_name = display_name.trim().to_owned();
        if display_name.is_empty() || display_name.chars().any(char::is_control) {
            return Err(io::Error::other("invalid linux login display name"));
        }
        if old_key == new_key {
            if let Some(record) = records.get_mut(&new_key) {
                record.display_name = display_name;
                record.active = active;
                self.write_map(&records)?;
            }
            return Ok(());
        }
        if let Some(mut record) = records.remove(&old_key) {
            record.username = new_key.clone();
            record.display_name = display_name;
            record.active = active;
            records.insert(new_key, record);
            self.write_map(&records)?;
        } else if let Some(record) = records.get_mut(&new_key) {
            record.display_name = display_name;
            record.active = active;
            self.write_map(&records)?;
        }
        Ok(())
    }

    pub fn remove(&self, username: &str) -> io::Result<()> {
        let _guard = write_lock()?;
        let mut records = self.read_map()?;
        let key = username.trim().to_ascii_lowercase();
        if records.remove(&key).is_some() {
            self.write_map(&records)?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn records(&self) -> io::Result<Vec<LinuxLoginRecord>> {
        Ok(self.read_map()?.into_values().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_verifier_records_and_syncs_changes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("linux-login.tsv");
        let store = LinuxLoginStore::new(&path);
        let hash = password_hash("correct horse battery staple").unwrap();
        assert!(hash.starts_with("$6$"));
        assert!(!hash.contains("correct horse"));
        store
            .upsert_hash("alice", "Alice Example", &hash, true)
            .unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let records = store.records().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].username, "alice");
        assert!(records[0].active);
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("correct horse battery staple"));
        assert!(text.contains("\t1\n"));

        store
            .update_identity("alice", "alice", "Alice Renamed", false)
            .unwrap();
        let records = store.records().unwrap();
        assert_eq!(records[0].display_name, "Alice Renamed");
        assert!(!records[0].active);
        store
            .update_identity("alice", "alicia", "Alicia", true)
            .unwrap();
        let records = store.records().unwrap();
        assert_eq!(records[0].username, "alicia");
        store.remove("alicia").unwrap();
        assert!(store.records().unwrap().is_empty());
    }

    #[test]
    fn rejects_reserved_usernames() {
        assert!(reserved_linux_username("root"));
        assert!(reserved_linux_username("rumahl-platform"));
        assert!(!reserved_linux_username("alice"));
    }
}
