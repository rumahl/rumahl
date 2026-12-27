use std::{
    collections::{HashMap, VecDeque},
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use rumahl_core::{FileError, UserId};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const MAX_NOTIFICATIONS: usize = 512;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
#[allow(clippy::enum_variant_names)]
pub(crate) enum NotificationRequest {
    NotificationShow {
        key: String,
        source: String,
        title: String,
        body: String,
        desktop_entry: String,
    },
    NotificationClose {
        key: String,
    },
    NotificationActions,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuntimeNotification {
    pub id: String,
    pub stream_id: String,
    pub app_id: String,
    pub source: String,
    pub title: String,
    pub body: String,
    pub desktop_entry: String,
    pub created_at: u64,
    guest_key: String,
}

#[derive(Serialize)]
pub(crate) struct NotificationAction {
    key: String,
    open: bool,
}

#[derive(Default)]
pub(crate) struct RuntimeNotifications {
    actions: Mutex<HashMap<String, VecDeque<NotificationAction>>>,
    files: Mutex<()>,
}

impl RuntimeNotifications {
    fn read(path: &Path) -> Result<Vec<RuntimeNotification>, FileError> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err(FileError::Unavailable),
        };
        let mut bytes = Vec::new();
        file.take(4 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| FileError::Unavailable)?;
        if bytes.len() > 4 * 1024 * 1024 {
            return Err(FileError::Limit);
        }
        serde_json::from_slice(&bytes).map_err(|_| FileError::Unavailable)
    }

    fn write(path: &Path, entries: &[RuntimeNotification]) -> Result<(), FileError> {
        let folder = path.parent().ok_or(FileError::Unavailable)?;
        fs::create_dir_all(folder).map_err(|_| FileError::Unavailable)?;
        let mut temp =
            tempfile::NamedTempFile::new_in(folder).map_err(|_| FileError::Unavailable)?;
        serde_json::to_writer(&mut temp, entries).map_err(|_| FileError::Unavailable)?;
        temp.flush().map_err(|_| FileError::Unavailable)?;
        temp.persist(path).map_err(|_| FileError::Unavailable)?;
        Ok(())
    }

    pub fn list(&self, root: &Path, user: UserId) -> Result<serde_json::Value, FileError> {
        let _lock = self.files.lock().map_err(|_| FileError::Unavailable)?;
        let entries = Self::read(&root.join(format!("{user}.json")))?;
        let entries = entries.into_iter().map(|entry| serde_json::json!({
            "id": entry.id, "streamId": entry.stream_id, "appId": entry.app_id, "source": entry.source,
            "title": entry.title, "body": entry.body, "desktopEntry": entry.desktop_entry, "createdAt": entry.created_at,
        })).collect::<Vec<_>>();
        Ok(serde_json::json!({ "notifications": entries }))
    }

    pub fn remove(
        &self,
        root: &Path,
        user: UserId,
        id: Uuid,
        open: bool,
        is_live: impl FnOnce(&str) -> bool,
    ) -> Result<(), FileError> {
        let _lock = self.files.lock().map_err(|_| FileError::Unavailable)?;
        let path = root.join(format!("{user}.json"));
        let mut entries = Self::read(&path)?;
        let Some(index) = entries.iter().position(|entry| entry.id == id.to_string()) else {
            return Ok(());
        };
        let entry = entries.remove(index);
        Self::write(&path, &entries)?;
        if !is_live(&entry.stream_id) {
            return Ok(());
        }
        let mut actions = self.actions.lock().map_err(|_| FileError::Unavailable)?;
        let queue = actions.entry(entry.stream_id).or_default();
        if queue.len() == MAX_NOTIFICATIONS {
            queue.pop_front();
        }
        queue.push_back(NotificationAction {
            key: entry.guest_key,
            open,
        });
        Ok(())
    }

    pub fn clear_actions(&self, stream: &str) {
        if let Ok(mut actions) = self.actions.lock() {
            actions.remove(stream);
        }
    }

    pub fn guest(
        &self,
        root: &Path,
        user: UserId,
        stream: &str,
        app: &str,
        request: NotificationRequest,
    ) -> Result<serde_json::Value, FileError> {
        use serde_json::json;
        if matches!(request, NotificationRequest::NotificationActions) {
            let actions = self
                .actions
                .lock()
                .map_err(|_| FileError::Unavailable)?
                .remove(stream)
                .unwrap_or_default();
            return Ok(json!({ "actions": actions }));
        }

        let _lock = self.files.lock().map_err(|_| FileError::Unavailable)?;
        let path = root.join(format!("{user}.json"));
        let mut entries = Self::read(&path)?;
        match request {
            NotificationRequest::NotificationShow {
                key,
                source,
                title,
                body,
                desktop_entry,
            } => {
                let plain = |text: &str| {
                    !text
                        .chars()
                        .any(|c| c.is_control() && c != '\n' && c != '\t')
                };
                if Uuid::parse_str(&key).is_err()
                    || source.len() > 128
                    || title.len() > 512
                    || body.len() > 2048
                    || desktop_entry.len() > 256
                    || !(plain(&source) && plain(&title) && plain(&body))
                    || !desktop_entry
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
                    || (title.trim().is_empty() && body.trim().is_empty())
                {
                    return Err(FileError::Invalid);
                }
                let index = entries
                    .iter()
                    .position(|entry| entry.stream_id == stream && entry.guest_key == key);
                if index.is_none() && entries.len() >= MAX_NOTIFICATIONS {
                    return Err(FileError::Limit);
                }
                let id = index
                    .map(|i| entries.remove(i).id)
                    .unwrap_or_else(|| Uuid::from_bytes(rand::random()).to_string());
                let created_at = u64::try_from(
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis(),
                )
                .unwrap_or_default();
                entries.insert(
                    0,
                    RuntimeNotification {
                        id,
                        stream_id: stream.into(),
                        app_id: app.into(),
                        source,
                        title,
                        body,
                        desktop_entry,
                        created_at,
                        guest_key: key,
                    },
                );
            }
            NotificationRequest::NotificationClose { key } => {
                if Uuid::parse_str(&key).is_err() {
                    return Err(FileError::Invalid);
                }
                let count = entries.len();
                entries.retain(|entry| entry.stream_id != stream || entry.guest_key != key);
                if entries.len() == count {
                    return Ok(json!({}));
                }
            }
            NotificationRequest::NotificationActions => unreachable!(),
        }
        Self::write(&path, &entries)?;
        Ok(json!({}))
    }
}
