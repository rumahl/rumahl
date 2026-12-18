//! Per-stream file chooser and explicitly selected personal-file shares.
use crate::{PolicyEngine, ShellIdentity, StreamIntent};
use base64::{Engine, engine::general_purpose::STANDARD};
use rumahl_core::{FileError, PersonalFile, PersonalFiles, UserId, personal_path_segments};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const BRIDGE_FILE_MESSAGE_LIMIT: u64 = 23 * 1024 * 1024;
const MAX_FILE: usize = rumahl_core::MAX_PERSONAL_FILE_BYTES as usize;
const MAX_TREE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ENTRIES: usize = 256;
const MAX_GRANTS: usize = 32;
const MAX_SELECTION: usize = 16;
const PICKER_TIMEOUT: Duration = Duration::from_secs(180);
const DROP_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_DROPS: usize = 4;
type Result<T> = std::result::Result<T, FileError>;

pub(crate) struct StreamFiles {
    files: Arc<dyn PersonalFiles>,
    policies: Arc<dyn PolicyEngine>,
    sessions: Mutex<HashMap<String, Shares>>,
    writes: Mutex<()>,
}

#[derive(Default)]
struct Shares {
    picker: Option<Picker>,
    grants: HashMap<String, String>,
    manual_shares: HashMap<String, Value>,
    subapps: Option<Vec<RuntimeSubapp>>,
    launches: Vec<String>,
    recent_launches: HashMap<String, Instant>,
    drops: HashMap<String, PendingDrop>,
}

struct PendingDrop {
    token: String,
    grant: String,
    name: String,
    directory: bool,
    started: Instant,
    stage: Option<String>,
    accepted: bool,
    action: String,
    result: Option<DropResult>,
}

#[derive(Clone)]
struct DropResult {
    accepted: bool,
    action: String,
}

fn prune_drops(shares: &mut Shares) {
    let now = Instant::now();
    let expired: Vec<String> = shares
        .drops
        .iter()
        .filter(|(_, drop)| now.saturating_duration_since(drop.started) >= DROP_TIMEOUT)
        .map(|(key, _)| key.clone())
        .collect();
    for key in expired {
        if let Some(drop) = shares.drops.remove(&key) {
            if shares.manual_shares.values().all(|share| {
                share.get("grant").and_then(Value::as_str) != Some(drop.grant.as_str())
            }) {
                shares.grants.remove(&drop.grant);
            }
        }
    }
}

fn drop_action(action: &str) -> &'static str {
    match action {
        "copy" => "copy",
        "move" => "move",
        "link" => "link",
        "ask" => "ask",
        _ => "none",
    }
}

fn drop_path_ok(path: &str) -> bool {
    path.len() > "/home/rumahl/".len()
        && path.len() <= 4096
        && path.starts_with("/home/rumahl/")
        && !path.chars().any(char::is_control)
        && !path.split('/').any(|part| part == "..")
}

struct Picker {
    key: String,
    mode: PickerMode,
    multiple: bool,
    name: String,
    started: Instant,
    answer: Option<Value>,
    manual: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum PickerMode {
    File,
    Folder,
    Save,
}

#[derive(Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
struct RuntimeSubapp {
    id: String,
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    #[serde(
        default,
        rename = "desktopEntry",
        skip_serializing_if = "String::is_empty"
    )]
    desktop_entry: String,
    #[serde(
        default,
        rename = "windowClass",
        skip_serializing_if = "String::is_empty"
    )]
    window_class: String,
}

pub(crate) fn read_subapp_index(path: &Path) -> Result<Value> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(cause) if cause.kind() == std::io::ErrorKind::NotFound => {
            return Ok(json!({"ready": false, "apps": []}));
        }
        Err(_) => return Err(FileError::Unavailable),
    };
    let mut bytes = Vec::new();
    file.take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| FileError::Unavailable)?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(FileError::Limit);
    }
    let apps: Vec<RuntimeSubapp> =
        serde_json::from_slice(&bytes).map_err(|_| FileError::Unavailable)?;
    Ok(json!({"ready": true, "apps": apps}))
}

fn write_subapp_index(path: &Path, apps: &[RuntimeSubapp]) -> Result<()> {
    let folder = path.parent().ok_or(FileError::Unavailable)?;
    std::fs::create_dir_all(folder).map_err(|_| FileError::Unavailable)?;
    let mut temp = tempfile::NamedTempFile::new_in(folder).map_err(|_| FileError::Unavailable)?;
    serde_json::to_writer(&mut temp, apps).map_err(|_| FileError::Unavailable)?;
    temp.flush().map_err(|_| FileError::Unavailable)?;
    temp.persist(path).map_err(|_| FileError::Unavailable)?;
    Ok(())
}

// Older installations already have Chromium desktop entries in the mirrored
// profile, even if they have never published an index. Read only their names
// and small PNGs. Launch and validation still happen inside the guest.
pub(crate) fn read_legacy_web_apps(profile: &Path) -> Vec<Value> {
    let data = profile.join("local-share");
    let directory = data.join("applications");
    if directory.canonicalize().ok().as_deref() != Some(directory.as_path()) {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(&directory) else {
        return Vec::new();
    };
    entries
        .take(512)
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let filename = entry.file_name();
            let filename = filename.to_str()?;
            let stem = filename.strip_suffix(".desktop")?;
            if !entry.file_type().ok()?.is_file() {
                return None;
            }
            let mut contents = String::new();
            std::fs::File::open(entry.path())
                .ok()?
                .take(65_537)
                .read_to_string(&mut contents)
                .ok()?;
            if contents.len() > 65_536 {
                return None;
            }
            let fields: HashMap<_, _> = contents
                .lines()
                .map(str::trim)
                .skip_while(|line| *line != "[Desktop Entry]")
                .skip(1)
                .take_while(|line| !line.starts_with('['))
                .filter_map(|line| line.split_once('='))
                .collect();
            let title = fields.get("Name")?.trim();
            if title.is_empty()
                || title.len() > 128
                || title.chars().any(char::is_control)
                || fields.get("Type") != Some(&"Application")
                || ["Hidden", "NoDisplay"]
                    .iter()
                    .any(|key| fields.get(key) == Some(&"true"))
                || !fields.get("Exec")?.split_ascii_whitespace().any(|arg| {
                    arg.strip_prefix("--app-id=").is_some_and(|id| {
                        id.len() == 32 && id.bytes().all(|byte| (b'a'..=b'p').contains(&byte))
                    })
                })
            {
                return None;
            }
            let id: String = Sha256::digest(filename.as_bytes())[..16]
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            let icon = ["48x48", "32x32"].into_iter().find_map(|size| {
                let path = data
                    .join("icons/hicolor")
                    .join(size)
                    .join("apps")
                    .join(format!("{stem}.png"));
                if !path.is_file() || path.canonicalize().ok()? != path {
                    return None;
                }
                let mut png = Vec::new();
                std::fs::File::open(path)
                    .ok()?
                    .take(18_433)
                    .read_to_end(&mut png)
                    .ok()?;
                let icon = STANDARD.encode(png);
                subapp_icon_ok(&icon).then_some(icon)
            });
            Some(json!(RuntimeSubapp {
                id,
                title: title.to_owned(),
                icon,
                desktop_entry: filename.trim_end_matches(".desktop").to_owned(),
                window_class: fields
                    .get("StartupWMClass")
                    .map_or("", |value| *value)
                    .to_owned(),
            }))
        })
        .take(64)
        .collect()
}

pub(crate) fn subapp_id_ok(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn subapp_icon_ok(icon: &str) -> bool {
    if icon.len() > 24_576 {
        return false;
    }
    let Ok(data) = STANDARD.decode(icon) else {
        return false;
    };
    if !data.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") || data.len() < 33 {
        return false;
    }
    data[16..24]
        .chunks_exact(4)
        .all(|dimension| dimension[..3] == [0; 3] && (1..=64).contains(&dimension[3]))
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum GuestRequest {
    Choose {
        mode: PickerMode,
        #[serde(default)]
        multiple: bool,
        #[serde(default)]
        name: String,
    },
    Answer {
        request: String,
    },
    Cancel {
        request: String,
    },
    Shared,
    DropPending,
    DropReady {
        token: String,
        path: String,
    },
    Subapps {
        apps: Vec<RuntimeSubapp>,
    },
    Manifest {
        grant: String,
    },
    Read {
        grant: String,
        path: String,
    },
    Write {
        grant: String,
        path: String,
        expected: Option<String>,
        data: String,
    },
    Mkdir {
        grant: String,
        path: String,
    },
    Notice {
        grant: String,
        issue: String,
    },
}

#[derive(Deserialize)]
pub struct PickerReply {
    pub request: String,
    #[serde(flatten)]
    selection: Selection,
}

impl PickerReply {
    pub fn is_cancelled(&self) -> bool {
        matches!(&self.selection, Selection::Cancel)
    }
}

#[derive(Deserialize)]
#[serde(tag = "selection", rename_all = "snake_case")]
enum Selection {
    Cancel,
    Open { ids: Vec<String> },
    Save { parent: String, name: String },
}

fn token() -> String {
    format!("{:032x}", rand::random::<u128>())
}

fn name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !matches!(name, "." | "..")
        && !name.contains(['/', '\\'])
        && !name.chars().any(char::is_control)
}

fn digest(bytes: &[u8]) -> String {
    STANDARD.encode(Sha256::digest(bytes))
}

pub fn file_error_code(error: FileError) -> &'static str {
    match error {
        FileError::Invalid => "invalid",
        FileError::Missing => "missing",
        FileError::Conflict => "conflict",
        FileError::Limit => "limit",
        FileError::Unavailable => "unavailable",
    }
}

impl StreamFiles {
    pub fn new(files: Arc<dyn PersonalFiles>, policies: Arc<dyn PolicyEngine>) -> Self {
        Self {
            files,
            policies,
            sessions: Mutex::default(),
            writes: Mutex::default(),
        }
    }

    pub fn forget(&self, stream: &str) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.remove(stream);
        }
    }

    fn file_limit(&self, owner: UserId) -> usize {
        let configured = self.policies.max_file_bytes(owner);
        if configured >= rumahl_core::UNLIMITED_QUOTA_BYTES {
            MAX_FILE
        } else {
            configured.min(MAX_FILE as u64) as usize
        }
    }

    fn check_write(&self, owner: UserId, length: usize, replaced: usize) -> Result<()> {
        if length > self.file_limit(owner) {
            return Err(FileError::Limit);
        }
        let quota = self.policies.personal_file_quota(owner);
        if quota < rumahl_core::UNLIMITED_QUOTA_BYTES {
            let used = self.files.usage(owner)?.saturating_sub(replaced as u64);
            if used.saturating_add(length as u64) > quota {
                return Err(FileError::Limit);
            }
        }
        Ok(())
    }

    pub fn subapps(&self, stream: &str) -> Result<Value> {
        let sessions = self.sessions.lock().map_err(|_| FileError::Unavailable)?;
        Ok(match sessions.get(stream) {
            Some(shares) if shares.subapps.is_some() => {
                json!({"apps": shares.subapps, "ready": true})
            }
            _ => json!({"apps": [], "ready": false}),
        })
    }

    pub fn launch_subapp(&self, stream: &str, id: &str) -> Result<()> {
        if !subapp_id_ok(id) {
            return Err(FileError::Invalid);
        }
        let mut sessions = self.sessions.lock().map_err(|_| FileError::Unavailable)?;
        let shares = sessions.get_mut(stream).ok_or(FileError::Missing)?;
        if !shares
            .subapps
            .as_ref()
            .is_some_and(|apps| apps.iter().any(|app| app.id == id))
        {
            return Err(FileError::Missing);
        }
        shares
            .recent_launches
            .retain(|_, time| time.elapsed() < std::time::Duration::from_secs(12));
        if shares.recent_launches.contains_key(id) {
            return Ok(());
        }
        if !shares.launches.iter().any(|pending| pending == id) {
            if shares.launches.len() >= 16 {
                return Err(FileError::Limit);
            }
            shares.launches.push(id.to_owned());
        }
        Ok(())
    }

    pub fn begin_drop(&self, owner: UserId, stream: &str, file_id: &str) -> Result<Value> {
        if file_id.is_empty() || file_id.len() > 128 || file_id == "root" {
            return Err(FileError::Invalid);
        }
        let entry = self.files.entry(owner, file_id)?;
        if !name_ok(&entry.name) {
            return Err(FileError::Invalid);
        }
        // Validate access to the whole selection before publishing a temporary
        // drop grant to the guest.
        self.manifest(owner, &entry.id)?;
        let mut sessions = self.sessions.lock().map_err(|_| FileError::Unavailable)?;
        let shares = sessions.entry(stream.to_owned()).or_default();
        prune_drops(shares);
        if shares.drops.len() >= MAX_DROPS || shares.grants.len() >= MAX_GRANTS {
            return Err(FileError::Limit);
        }
        let drop_token = token();
        let grant = token();
        let name = entry.name;
        let directory = entry.directory;
        shares.grants.insert(grant.clone(), entry.id.clone());
        shares.drops.insert(
            drop_token.clone(),
            PendingDrop {
                token: drop_token.clone(),
                grant,
                name: name.clone(),
                directory,
                started: Instant::now(),
                stage: None,
                accepted: false,
                action: "none".to_owned(),
                result: None,
            },
        );
        Ok(json!({"token": drop_token, "name": name, "directory": directory}))
    }

    pub fn drop_stage(&self, stream: &str, token: &str) -> Result<Option<String>> {
        let mut sessions = self.sessions.lock().map_err(|_| FileError::Unavailable)?;
        let shares = sessions.entry(stream.to_owned()).or_default();
        prune_drops(shares);
        let drop = shares.drops.get(token).ok_or(FileError::Missing)?;
        Ok(drop.stage.clone())
    }

    pub fn drop_snapshot(&self, stream: &str, token: &str) -> Result<Value> {
        let mut sessions = self.sessions.lock().map_err(|_| FileError::Unavailable)?;
        let shares = sessions.entry(stream.to_owned()).or_default();
        prune_drops(shares);
        let drop = shares.drops.get(token).ok_or(FileError::Missing)?;
        Ok(json!({
            "accepted": drop.accepted,
            "action": drop.action,
            "pending": drop.result.is_none(),
        }))
    }

    pub fn set_drop_state(&self, stream: &str, token: &str, accepted: bool, action: &str) {
        let Ok(mut sessions) = self.sessions.lock() else {
            return;
        };
        let Some(shares) = sessions.get_mut(stream) else {
            return;
        };
        let Some(drop) = shares.drops.get_mut(token) else {
            return;
        };
        drop.accepted = accepted;
        drop.action = drop_action(action).to_owned();
    }

    pub fn set_drop_result(&self, stream: &str, token: &str, accepted: bool, action: &str) {
        let Ok(mut sessions) = self.sessions.lock() else {
            return;
        };
        let Some(shares) = sessions.get_mut(stream) else {
            return;
        };
        let Some(drop) = shares.drops.get_mut(token) else {
            return;
        };
        let action = drop_action(action).to_owned();
        let effective = accepted && action != "none";
        drop.accepted = effective;
        drop.action = action.clone();
        drop.result = Some(DropResult {
            accepted: effective,
            action: if effective { action } else { "none".to_owned() },
        });
    }

    pub fn finalize_drop(&self, stream: &str, token: &str) -> Result<Option<Value>> {
        let mut sessions = self.sessions.lock().map_err(|_| FileError::Unavailable)?;
        let Some(shares) = sessions.get_mut(stream) else {
            return Ok(None);
        };
        prune_drops(shares);
        let Some(drop) = shares.drops.get(token) else {
            return Ok(None);
        };
        let Some(result) = drop.result.clone() else {
            return Ok(None);
        };
        let drop = shares.drops.remove(token).ok_or(FileError::Missing)?;
        let accepted = result.accepted && shares.grants.contains_key(&drop.grant);
        if accepted {
            shares.manual_shares.insert(
                drop.grant.clone(),
                json!({
                    "grant": drop.grant,
                    "name": drop.name,
                    "directory": drop.directory,
                }),
            );
        } else {
            shares.grants.remove(&drop.grant);
        }
        Ok(Some(json!({
            "accepted": accepted,
            "action": if accepted { result.action } else { "none".to_owned() },
        })))
    }

    pub fn cancel_drop(&self, stream: &str, token: &str) -> bool {
        let Ok(mut sessions) = self.sessions.lock() else {
            return false;
        };
        let Some(shares) = sessions.get_mut(stream) else {
            return false;
        };
        let Some(drop) = shares.drops.remove(token) else {
            return false;
        };
        shares.grants.remove(&drop.grant);
        true
    }

    pub fn begin_share(&self, stream: &str, directory: bool) -> Result<Value> {
        let mut sessions = self.sessions.lock().map_err(|_| FileError::Unavailable)?;
        let shares = sessions.entry(stream.to_owned()).or_default();
        if shares
            .picker
            .as_ref()
            .is_some_and(|picker| picker.started.elapsed() < PICKER_TIMEOUT)
        {
            return Err(FileError::Conflict);
        }
        let key = token();
        shares.picker = Some(Picker {
            key: key.clone(),
            mode: if directory {
                PickerMode::Folder
            } else {
                PickerMode::File
            },
            multiple: !directory,
            name: String::new(),
            started: Instant::now(),
            answer: None,
            manual: true,
        });
        Ok(json!({"request": key}))
    }

    pub fn picker_info(&self, stream: &str, request: &str) -> Result<Value> {
        let sessions = self.sessions.lock().map_err(|_| FileError::Unavailable)?;
        let picker = sessions
            .get(stream)
            .and_then(|shares| shares.picker.as_ref())
            .filter(|picker| {
                picker.key == request
                    && picker.started.elapsed() < PICKER_TIMEOUT
                    && picker.answer.is_none()
            })
            .ok_or(FileError::Missing)?;
        Ok(
            json!({"mode": picker.mode, "multiple": picker.multiple, "name": picker.name, "manual": picker.manual}),
        )
    }

    pub fn reply(&self, stream: &str, owner: UserId, reply: PickerReply) -> Result<()> {
        let mut sessions = self.sessions.lock().map_err(|_| FileError::Unavailable)?;
        let shares = sessions.get_mut(stream).ok_or(FileError::Missing)?;
        let picker = shares
            .picker
            .as_mut()
            .filter(|picker| {
                picker.key == reply.request
                    && picker.started.elapsed() < PICKER_TIMEOUT
                    && picker.answer.is_none()
            })
            .ok_or(FileError::Missing)?;
        if matches!(reply.selection, Selection::Cancel) {
            if picker.manual {
                shares.picker = None;
            } else {
                picker.answer = Some(json!({"cancelled": true}));
            }
            return Ok(());
        }
        let selected = match reply.selection {
            Selection::Open { ids } if picker.mode != PickerMode::Save => {
                if ids.is_empty() || ids.len() > if picker.multiple { MAX_SELECTION } else { 1 } {
                    return Err(FileError::Invalid);
                }
                let mut selected = Vec::new();
                for id in ids {
                    if id == "root" || selected.iter().any(|entry: &PersonalFile| entry.id == id) {
                        return Err(FileError::Invalid);
                    }
                    let entry = self.files.entry(owner, &id)?;
                    if entry.directory != (picker.mode == PickerMode::Folder)
                        || !name_ok(&entry.name)
                    {
                        return Err(FileError::Invalid);
                    }
                    selected.push(entry);
                }
                selected
            }
            Selection::Save { parent, name }
                if picker.mode == PickerMode::Save && name_ok(&name) =>
            {
                if shares.grants.len() >= MAX_GRANTS {
                    return Err(FileError::Limit);
                }
                self.check_write(owner, 0, 0)?;
                self.files.create(owner, &parent, &name, Some(Vec::new()))?;
                vec![self.child(owner, &parent, &name)?]
            }
            _ => return Err(FileError::Invalid),
        };
        let new_count = selected
            .iter()
            .filter(|entry| !shares.grants.values().any(|id| id == &entry.id))
            .count();
        if shares.grants.len() + new_count > MAX_GRANTS {
            return Err(FileError::Limit);
        }
        let mut grants = Vec::new();
        for entry in selected {
            // Validate the entire selection before publishing any access.
            self.manifest(owner, &entry.id)?;
            let key = shares
                .grants
                .iter()
                .find_map(|(key, id)| (id == &entry.id).then(|| key.clone()))
                .unwrap_or_else(token);
            grants.push((key, entry));
        }
        let answer: Vec<_> = grants
            .into_iter()
            .map(|(key, entry)| {
                shares.grants.insert(key.clone(), entry.id);
                json!({"grant": key, "name": entry.name, "directory": entry.directory})
            })
            .collect();
        if picker.manual {
            for share in answer {
                if let Some(key) = share["grant"].as_str() {
                    shares.manual_shares.insert(key.to_owned(), share);
                }
            }
            shares.picker = None;
        } else {
            picker.answer = Some(json!({"shares": answer}));
        }
        Ok(())
    }

    pub fn guest(
        &self,
        stream: &str,
        identity: ShellIdentity,
        payload: Value,
        subapp_index: Option<&Path>,
    ) -> Result<(Value, Option<StreamIntent>)> {
        let request: GuestRequest =
            serde_json::from_value(payload).map_err(|_| FileError::Invalid)?;
        let owner = identity.user_id;
        let mut sessions = self.sessions.lock().map_err(|_| FileError::Unavailable)?;
        let shares = sessions.entry(stream.to_owned()).or_default();
        let reply = match request {
            GuestRequest::Choose {
                mode,
                multiple,
                name,
            } => {
                if shares
                    .picker
                    .as_ref()
                    .is_some_and(|picker| picker.started.elapsed() < PICKER_TIMEOUT)
                {
                    return Err(FileError::Conflict);
                }
                let key = token();
                shares.picker = Some(Picker {
                    key: key.clone(),
                    mode,
                    multiple: multiple && mode == PickerMode::File,
                    name: if name_ok(&name) { name } else { String::new() },
                    started: Instant::now(),
                    answer: None,
                    manual: false,
                });
                let mut intent = StreamIntent::new("file-picker");
                intent.page = Some(key.clone());
                return Ok((json!({"request": key}), Some(intent)));
            }
            GuestRequest::Answer { request } => {
                let picker = shares
                    .picker
                    .as_mut()
                    .filter(|picker| picker.key == request)
                    .ok_or(FileError::Missing)?;
                if picker.started.elapsed() >= PICKER_TIMEOUT {
                    shares.picker = None;
                    json!({"cancelled": true})
                } else if let Some(answer) = picker.answer.take() {
                    shares.picker = None;
                    answer
                } else {
                    json!({"pending": true})
                }
            }
            GuestRequest::Cancel { request } => {
                if shares
                    .picker
                    .as_ref()
                    .is_some_and(|picker| picker.key == request && picker.answer.is_none())
                {
                    shares.picker = None;
                }
                json!({})
            }
            GuestRequest::Notice { grant, issue } => {
                if !shares.grants.contains_key(&grant)
                    || !matches!(issue.as_str(), "conflict" | "unavailable")
                {
                    return Err(FileError::Invalid);
                }
                let mut intent = StreamIntent::new("file-sync");
                intent.page = Some(issue);
                return Ok((json!({}), Some(intent)));
            }
            GuestRequest::Subapps { mut apps } => {
                if apps.len() > 64
                    || apps.iter().any(|app| {
                        !subapp_id_ok(&app.id)
                            || app.title.trim().is_empty()
                            || app.title.len() > 128
                            || app.title.chars().any(char::is_control)
                    })
                {
                    return Err(FileError::Invalid);
                }
                apps.sort_by(|left, right| left.id.cmp(&right.id));
                apps.dedup_by(|left, right| left.id == right.id);
                for app in &mut apps {
                    for identity in [&mut app.desktop_entry, &mut app.window_class] {
                        if identity.len() > 256
                            || !identity.bytes().all(|c| {
                                c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_')
                            })
                        {
                            identity.clear();
                        }
                    }
                    if app
                        .icon
                        .as_deref()
                        .is_some_and(|icon| !subapp_icon_ok(icon))
                    {
                        app.icon = None;
                    }
                }
                if shares.subapps.as_ref() != Some(&apps) {
                    if let Some(path) = subapp_index {
                        write_subapp_index(path, &apps)?;
                    }
                    shares.subapps = Some(apps);
                }
                let launches = std::mem::take(&mut shares.launches);
                for id in &launches {
                    shares.recent_launches.insert(id.clone(), Instant::now());
                }
                json!({"launch": launches})
            }
            GuestRequest::Shared => {
                json!({"shares": shares.manual_shares.values().collect::<Vec<_>>()})
            }
            GuestRequest::DropPending => {
                prune_drops(shares);
                json!({
                    "drops": shares.drops.values().map(|drop| json!({
                        "token": drop.token,
                        "grant": drop.grant,
                        "name": drop.name,
                        "directory": drop.directory,
                    })).collect::<Vec<_>>()
                })
            }
            GuestRequest::DropReady { token, path } => {
                if !drop_path_ok(&path) {
                    return Err(FileError::Invalid);
                }
                let drop = shares.drops.get_mut(&token).ok_or(FileError::Missing)?;
                drop.stage = Some(path);
                json!({"ok": true})
            }
            GuestRequest::Manifest { grant } => {
                let root = shares
                    .grants
                    .get(&grant)
                    .cloned()
                    .ok_or(FileError::Missing)?;
                drop(sessions);
                json!({"entries": self.manifest(owner, &root)?})
            }
            GuestRequest::Read { grant, path } => {
                let root = shares
                    .grants
                    .get(&grant)
                    .cloned()
                    .ok_or(FileError::Missing)?;
                drop(sessions);
                let entry = self.resolve_path(owner, &root, &path)?;
                let data = self.read_file(owner, &entry)?;
                json!({"digest": digest(&data), "data": STANDARD.encode(data)})
            }
            GuestRequest::Write {
                grant,
                path,
                expected,
                data,
            } => {
                let root = shares
                    .grants
                    .get(&grant)
                    .cloned()
                    .ok_or(FileError::Missing)?;
                drop(sessions);
                if data.len() > MAX_FILE.div_ceil(3) * 4 {
                    return Err(FileError::Limit);
                }
                let data = STANDARD.decode(data).map_err(|_| FileError::Invalid)?;
                let _guard = self.writes.lock().map_err(|_| FileError::Unavailable)?;
                let hash = digest(&data);
                if let Some(expected) = expected {
                    let entry = self.resolve_path(owner, &root, &path)?;
                    let existing = self.read_file(owner, &entry)?;
                    if digest(&existing) != expected {
                        return Err(FileError::Conflict);
                    }
                    self.check_write(owner, data.len(), existing.len())?;
                    self.files
                        .replace_if_unchanged(owner, &entry, &existing, data)?;
                } else {
                    let (parent, name) = self.child_parent(owner, &root, &path)?;
                    self.check_write(owner, data.len(), 0)?;
                    self.files.create(owner, &parent.id, &name, Some(data))?;
                }
                json!({"digest": hash})
            }
            GuestRequest::Mkdir { grant, path } => {
                let root = shares
                    .grants
                    .get(&grant)
                    .cloned()
                    .ok_or(FileError::Missing)?;
                drop(sessions);
                let (parent, name) = self.child_parent(owner, &root, &path)?;
                self.files.create(owner, &parent.id, &name, None)?;
                json!({})
            }
        };
        Ok((reply, None))
    }

    fn child(&self, owner: UserId, parent: &str, name: &str) -> Result<PersonalFile> {
        let (items, _) = self
            .files
            .list_page(owner, parent, 0, MAX_ENTRIES + 1, Some(name))?;
        items
            .into_iter()
            .find(|entry| entry.name == name)
            .ok_or(FileError::Missing)
    }

    fn resolve_path(&self, owner: UserId, root: &str, path: &str) -> Result<PersonalFile> {
        let parts = personal_path_segments(path)?;
        if parts.len() > 16 || parts.join("/") != path {
            return Err(FileError::Invalid);
        }
        let mut entry = self.files.entry(owner, root)?;
        for part in parts {
            if !entry.directory {
                return Err(FileError::Invalid);
            }
            entry = self.child(owner, &entry.id, part)?;
        }
        Ok(entry)
    }

    fn child_parent(
        &self,
        owner: UserId,
        root: &str,
        path: &str,
    ) -> Result<(PersonalFile, String)> {
        let (relative, name) = path.rsplit_once('/').unwrap_or(("", path));
        if !name_ok(name) || path.starts_with('/') {
            return Err(FileError::Invalid);
        }
        let parent = self.resolve_path(owner, root, relative)?;
        if !parent.directory {
            return Err(FileError::Invalid);
        }
        Ok((parent, name.to_owned()))
    }

    fn read_file(&self, owner: UserId, entry: &PersonalFile) -> Result<Vec<u8>> {
        if entry.directory {
            return Err(FileError::Invalid);
        }
        // The home repository may include sealing overhead in directory listings.
        if entry.size > self.file_limit(owner) as u64 + 1024 {
            return Err(FileError::Limit);
        }
        let (_, data) = self.files.read(owner, &entry.id)?;
        if data.len() > self.file_limit(owner) {
            return Err(FileError::Limit);
        }
        Ok(data)
    }

    fn manifest(&self, owner: UserId, root: &str) -> Result<Vec<Value>> {
        let mut queue = vec![(String::new(), self.files.entry(owner, root)?, 0)];
        let mut result = Vec::new();
        let mut total = 0u64;
        while let Some((path, entry, depth)) = queue.pop() {
            if depth > 16 || path.len() > 4096 || result.len() >= MAX_ENTRIES {
                return Err(FileError::Limit);
            }
            if entry.directory {
                let (children, count) =
                    self.files
                        .list_page(owner, &entry.id, 0, MAX_ENTRIES, None)?;
                if count as usize + queue.len() + result.len() >= MAX_ENTRIES {
                    return Err(FileError::Limit);
                }
                for child in children {
                    if !name_ok(&child.name) {
                        return Err(FileError::Invalid);
                    }
                    let child_path = if path.is_empty() {
                        child.name.clone()
                    } else {
                        format!("{path}/{}", child.name)
                    };
                    queue.push((child_path, child, depth + 1));
                }
                result.push(json!({"path": path, "directory": true}));
            } else {
                let data = self.read_file(owner, &entry)?;
                total = total.saturating_add(data.len() as u64);
                if total > MAX_TREE_BYTES {
                    return Err(FileError::Limit);
                }
                result.push(json!({"path": path, "directory": false, "digest": digest(&data)}));
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RegisteredStreamProvider, StreamEndpoint, StreamProvider};
    use rumahl_core::SessionId;
    use rumahl_persistence_sqlite::SqlitePersonalFiles;

    struct DefaultPolicy;
    impl PolicyEngine for DefaultPolicy {}

    #[test]
    fn saved_guest_file_writes_back_through_the_root_manifest_entry() {
        let directory = tempfile::tempdir().unwrap();
        let files =
            Arc::new(SqlitePersonalFiles::open(directory.path().join("files.sqlite")).unwrap());
        let owner = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let access = StreamFiles::new(files.clone(), Arc::new(DefaultPolicy));
        let stream = "00000000-0000-4000-8000-000000000001";
        let chooser = access
            .guest(
                stream,
                owner,
                json!({"op": "choose", "mode": "save", "name": "saved.txt"}),
                None,
            )
            .unwrap()
            .0;
        let request = chooser["request"].as_str().unwrap();
        let reply = serde_json::from_value(json!({
            "request": request,
            "selection": "save",
            "parent": "root",
            "name": "saved.txt"
        }))
        .unwrap();
        access.reply(stream, owner.user_id, reply).unwrap();
        let answer = access
            .guest(
                stream,
                owner,
                json!({"op": "answer", "request": request}),
                None,
            )
            .unwrap()
            .0;
        let grant = answer["shares"][0]["grant"].as_str().unwrap();
        let manifest = access
            .guest(
                stream,
                owner,
                json!({"op": "manifest", "grant": grant}),
                None,
            )
            .unwrap()
            .0;
        assert_eq!(manifest["entries"].as_array().unwrap().len(), 1);
        assert_eq!(manifest["entries"][0]["path"], "");
        let empty = access
            .guest(
                stream,
                owner,
                json!({"op": "read", "grant": grant, "path": ""}),
                None,
            )
            .unwrap()
            .0;
        assert_eq!(empty["data"], "");
        let written = access
            .guest(
                stream,
                owner,
                json!({
                    "op": "write",
                    "grant": grant,
                    "path": "",
                    "expected": empty["digest"],
                    "data": STANDARD.encode("saved content")
                }),
                None,
            )
            .unwrap();
        let _ = written;
        let read = access
            .guest(
                stream,
                owner,
                json!({"op": "read", "grant": grant, "path": ""}),
                None,
            )
            .unwrap()
            .0;
        assert_eq!(read["data"], STANDARD.encode("saved content"));
        let (id, _) = files.resolve_path(owner.user_id, "saved.txt").unwrap();
        assert_eq!(files.read(owner.user_id, &id).unwrap().1, b"saved content");
    }

    #[test]
    fn drops_are_staged_privately_and_only_shared_after_the_app_accepts() {
        let directory = tempfile::tempdir().unwrap();
        let files =
            Arc::new(SqlitePersonalFiles::open(directory.path().join("files.sqlite")).unwrap());
        let owner = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        files
            .create(
                owner.user_id,
                "root",
                "dragged.txt",
                Some(b"hello".to_vec()),
            )
            .unwrap();
        let (note, _) = files.resolve_path(owner.user_id, "dragged.txt").unwrap();
        let access = StreamFiles::new(files, Arc::new(DefaultPolicy));
        let stream = "00000000-0000-4000-8000-000000000001";

        let started = access.begin_drop(owner.user_id, stream, &note).unwrap();
        let token = started["token"].as_str().unwrap();
        let pending = access
            .guest(stream, owner, json!({"op": "drop_pending"}), None)
            .unwrap()
            .0;
        assert_eq!(pending["drops"].as_array().unwrap().len(), 1);
        let grant = pending["drops"][0]["grant"].as_str().unwrap().to_owned();
        access
            .guest(
                stream,
                owner,
                json!({"op": "drop_ready", "token": token, "path": "/home/rumahl/Files/dragged.txt"}),
                None,
            )
            .unwrap();
        assert_eq!(
            access.drop_stage(stream, token).unwrap().as_deref(),
            Some("/home/rumahl/Files/dragged.txt")
        );
        let before = access
            .guest(stream, owner, json!({"op": "shared"}), None)
            .unwrap()
            .0;
        assert!(before["shares"].as_array().unwrap().is_empty());

        access.set_drop_result(stream, token, true, "copy");
        let accepted = access.finalize_drop(stream, token).unwrap().unwrap();
        assert_eq!(accepted["accepted"], true);
        let after = access
            .guest(stream, owner, json!({"op": "shared"}), None)
            .unwrap()
            .0;
        assert_eq!(after["shares"][0]["grant"], grant);

        let rejected_start = access.begin_drop(owner.user_id, stream, &note).unwrap();
        let rejected_token = rejected_start["token"].as_str().unwrap();
        let rejected_pending = access
            .guest(stream, owner, json!({"op": "drop_pending"}), None)
            .unwrap()
            .0;
        let rejected_grant = rejected_pending["drops"]
            .as_array()
            .unwrap()
            .iter()
            .find(|drop| drop["token"] == rejected_token)
            .unwrap()["grant"]
            .as_str()
            .unwrap()
            .to_owned();
        access
            .guest(
                stream,
                owner,
                json!({"op": "drop_ready", "token": rejected_token, "path": "/home/rumahl/Files/dragged.txt"}),
                None,
            )
            .unwrap();
        access.set_drop_result(stream, rejected_token, false, "none");
        let rejected = access
            .finalize_drop(stream, rejected_token)
            .unwrap()
            .unwrap();
        assert_eq!(rejected["accepted"], false);
        let after_reject = access
            .guest(stream, owner, json!({"op": "shared"}), None)
            .unwrap()
            .0;
        assert_eq!(after_reject["shares"].as_array().unwrap().len(), 1);
        assert!(
            after_reject["shares"]
                .as_array()
                .unwrap()
                .iter()
                .all(|share| share["grant"] != rejected_grant)
        );
        assert_eq!(
            access.guest(
                stream,
                owner,
                json!({"op": "manifest", "grant": rejected_grant}),
                None
            ),
            Err(FileError::Missing)
        );
    }

    #[test]
    fn legacy_index_reads_installed_pwas_without_a_running_guest() {
        let profile = tempfile::tempdir().unwrap();
        let data = profile.path().join("local-share/applications");
        std::fs::create_dir_all(&data).unwrap();
        let filename = "chrome-bmifonmlphcmjamnadlpfmlalgbcdbci-Default.desktop";
        std::fs::write(
            data.join(filename),
            "[Desktop Entry]\nType=Application\nName=VS Code\nExec=google-chrome --app-id=bmifonmlphcmjamnadlpfmlalgbcdbci\n",
        ).unwrap();
        std::fs::write(
            data.join("selkies-desktop-files.desktop"),
            "[Desktop Entry]\nType=Application\nName=Files\nExec=files\n",
        )
        .unwrap();
        let entries = read_legacy_web_apps(profile.path());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["title"], "VS Code");
        assert_eq!(entries[0]["id"].as_str().unwrap().len(), 32);
    }

    #[test]
    fn chooser_grants_are_bound_to_the_stream_and_conflicts_preserve_files() {
        let directory = tempfile::tempdir().unwrap();
        let files =
            Arc::new(SqlitePersonalFiles::open(directory.path().join("files.sqlite")).unwrap());
        let owner = ShellIdentity {
            user_id: UserId::new(),
            session_id: SessionId::new(),
        };
        let other_login = ShellIdentity {
            session_id: SessionId::new(),
            ..owner
        };
        let provider = RegisteredStreamProvider::new();
        provider.enable_file_picker(files.clone(), Arc::new(DefaultPolicy));
        let index = directory.path().join("subapp-index");
        provider.set_subapp_index(index.clone());
        let installation = rumahl_core::InstallationId::new();
        let stream = "00000000-0000-4000-8000-000000000001";
        let other_stream = "00000000-0000-4000-8000-000000000002";
        for id in [stream, other_stream] {
            provider
                .register_endpoint(
                    StreamEndpoint::new(
                        id,
                        "Linux app",
                        owner,
                        directory.path().join("engine.sock"),
                    )
                    .unwrap()
                    .for_installation(installation, Some("com.rumahl.test")),
                )
                .unwrap();
        }
        let subapp = "c3c0d812442e40dc9a6fd6b0928b51f4";
        assert_eq!(
            provider.runtime_subapps(owner, stream).unwrap()["ready"],
            false
        );
        let catalog = json!({
            "op": "subapps",
            "apps": [{"id": subapp, "title": "Test subapp", "icon": "not a PNG"}]
        });
        provider
            .guest_file_request(stream, catalog.clone())
            .unwrap();
        assert_eq!(
            provider.runtime_subapps(owner, stream).unwrap()["apps"][0]["id"],
            subapp
        );
        assert!(
            provider.runtime_subapps(owner, stream).unwrap()["apps"][0]
                .get("icon")
                .is_none()
        );
        assert_eq!(
            provider.launch_runtime_subapp(other_login, stream, subapp),
            Err(FileError::Missing)
        );
        assert_eq!(
            provider.launch_runtime_subapp(owner, other_stream, subapp),
            Err(FileError::Missing)
        );
        provider
            .launch_runtime_subapp(owner, stream, subapp)
            .unwrap();
        provider
            .launch_runtime_subapp(owner, stream, subapp)
            .unwrap();
        assert_eq!(
            provider
                .guest_file_request(stream, catalog.clone())
                .unwrap()["launch"],
            json!([subapp])
        );
        assert_eq!(
            provider.guest_file_request(stream, catalog).unwrap()["launch"],
            json!([])
        );

        files
            .create(owner.user_id, "root", "Selected", None)
            .unwrap();
        let (folder, _) = files.resolve_path(owner.user_id, "Selected").unwrap();
        files
            .create(owner.user_id, &folder, "note.txt", Some(b"start".to_vec()))
            .unwrap();
        let (note, _) = files
            .resolve_path(owner.user_id, "Selected/note.txt")
            .unwrap();

        let picker = provider
            .guest_file_request(stream, json!({"op":"choose","mode":"folder"}))
            .unwrap();
        let request = picker["request"].as_str().unwrap();
        assert!(
            provider
                .take_intents(other_login, stream)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            provider.take_intents(owner, stream).unwrap()[0]
                .page
                .as_deref(),
            Some(request)
        );
        assert_eq!(
            provider.file_picker_info(other_login, stream, request),
            Err(FileError::Missing)
        );
        let reply =
            serde_json::from_value(json!({"request":request,"selection":"open","ids":[folder]}))
                .unwrap();
        provider.file_picker_reply(owner, stream, reply).unwrap();

        let answer = provider
            .guest_file_request(stream, json!({"op":"answer","request":request}))
            .unwrap();
        let grant = answer["shares"][0]["grant"].as_str().unwrap();
        let read = json!({"op":"read","grant":grant,"path":"note.txt"});
        assert_eq!(
            provider.guest_file_request(other_stream, read.clone()),
            Err(FileError::Missing)
        );
        assert_eq!(
            provider.guest_file_request(
                stream,
                json!({"op":"read","grant":grant,"path":"../private"})
            ),
            Err(FileError::Invalid)
        );
        let original = provider.guest_file_request(stream, read.clone()).unwrap();
        assert_eq!(original["data"], STANDARD.encode("start"));
        files
            .write(owner.user_id, &note, b"Files edit".to_vec())
            .unwrap();
        assert_eq!(provider.guest_file_request(stream, json!({
            "op":"write", "grant":grant, "path":"note.txt", "expected":original["digest"], "data":STANDARD.encode("Linux edit")
        })), Err(FileError::Conflict));
        let latest = provider.guest_file_request(stream, read).unwrap();
        assert_eq!(latest["data"], STANDARD.encode("Files edit"));
        provider.guest_file_request(stream, json!({
            "op":"write", "grant":grant, "path":"note.txt", "expected":latest["digest"], "data":STANDARD.encode("Linux edit")
        })).unwrap();
        assert_eq!(files.read(owner.user_id, &note).unwrap().1, b"Linux edit");
        let manual = provider.begin_file_share(owner, stream, true).unwrap();
        let reply = serde_json::from_value(json!({
            "request": manual["request"], "selection": "open", "ids": [folder]
        }))
        .unwrap();
        provider.file_picker_reply(owner, stream, reply).unwrap();
        let inbox = provider
            .guest_file_request(stream, json!({"op":"shared"}))
            .unwrap();
        assert_eq!(inbox["shares"][0]["grant"], grant);
        assert!(
            provider
                .guest_file_request(other_stream, json!({"op":"shared"}))
                .unwrap()["shares"]
                .as_array()
                .unwrap()
                .is_empty()
        );

        provider.remove(stream);
        let restored = RegisteredStreamProvider::new();
        restored.set_subapp_index(index);
        assert_eq!(
            restored
                .installed_subapps(owner.user_id, installation, "com.rumahl.test")
                .unwrap()["apps"][0]["id"],
            subapp
        );
        assert_eq!(
            restored
                .installed_subapps(UserId::new(), installation, "com.rumahl.test")
                .unwrap()["ready"],
            false
        );
        assert!(
            provider
                .guest_file_request(stream, json!({"op":"manifest","grant":grant}))
                .is_err()
        );
    }
}
